use crate::error::BackendError;
use crate::facts::{Bridge, Facts, Signature};
use crate::mono::{self, Instance};
use crate::syntax;
use crate::tail;
use crate::types::{Declared, Layout, Member, Passing, Repr, Type, Variant, kind_tag, origin_tag};
use compiler::analysis::compilable::{CheckedBody, CompilableProgram, TestProgram};
use compiler::analysis::ownership::{
    Block, Cleanup, Mir, Operation, Place, Projection, SlotIndex, Terminator,
};
use compiler::analysis::scalars::{BodyOwner, Site};
use compiler::analysis::typed::TypedReport;
use compiler::loader::{DeclarationId, DeclarationKind, Graph};
use compiler::parser::NodeId;
use inkwell::attributes::{Attribute, AttributeLoc};
use inkwell::basic_block::BasicBlock;
use inkwell::builder::{Builder, BuilderError};
use inkwell::context::Context;
use inkwell::intrinsics::Intrinsic;
use inkwell::module::{Linkage, Module as LlvmModule};
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine,
};
use inkwell::types::{
    AnyType, ArrayType, BasicMetadataTypeEnum, FunctionType, IntType, PointerType, StructType,
};
use inkwell::values::{
    BasicMetadataValueEnum, FunctionValue, GlobalValue, IntValue, PointerValue, ValueKind,
};
use inkwell::{AddressSpace, IntPredicate, OptimizationLevel};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const STARTUP: &str = "rill_startup";
const STARTUP_CLEANUP: &str = "rill_startup_cleanup";
const OVERFLOW_MESSAGE: &str = "attempt to add with overflow";
const SUBTRACT_OVERFLOW_MESSAGE: &str = "attempt to subtract with overflow";
const MULTIPLY_OVERFLOW_MESSAGE: &str = "attempt to multiply with overflow";
const DIVIDE_BY_ZERO_MESSAGE: &str = "attempt to divide by zero";
const REMAINDER_BY_ZERO_MESSAGE: &str = "attempt to calculate the remainder with a divisor of zero";
const DIVIDE_OVERFLOW_MESSAGE: &str = "attempt to divide with overflow";
const REMAINDER_OVERFLOW_MESSAGE: &str = "attempt to calculate the remainder with overflow";
const NEGATE_OVERFLOW_MESSAGE: &str = "attempt to negate with overflow";
const TEST_OPERAND_I32: &str = "rill_rt_test_operand_i32";
const TEST_OPERAND_BOOL: &str = "rill_rt_test_operand_bool";
const LEFT_SIDE: u64 = 0;
const RIGHT_SIDE: u64 = 1;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Body {
    Startup,
    Declaration(Declared),
}

#[derive(Clone)]
struct Slot<'ctx> {
    ptr: PointerValue<'ctx>,
    ty: Type,
    layout: Layout,
}

struct Frame<'ctx> {
    function: FunctionValue<'ctx>,
    entry: BasicBlock<'ctx>,
    slots: BTreeMap<NodeId, Slot<'ctx>>,
    slot_types: BTreeMap<NodeId, Type>,
    substitution: Vec<Type>,
    expectation: bool,
    comparison: Option<NodeId>,
    result: Option<PointerValue<'ctx>>,
    result_type: Option<Type>,
}

enum Flow {
    Continue,
    Diverged,
}

fn built<T>(result: Result<T, BuilderError>) -> Result<T, BackendError> {
    result.map_err(|error| BackendError::internal(error.to_string()))
}

fn body_key(body: &CheckedBody<'_, '_>) -> Body {
    match body.owner() {
        BodyOwner::Startup => Body::Startup,
        BodyOwner::Declaration(id) => Body::Declaration(Declared(id.clone())),
    }
}

fn slot_types(mir: &Mir<'_>, substitution: &[Type]) -> BTreeMap<NodeId, Type> {
    let mut first = BTreeMap::new();
    for (node, term) in mir.slot_types() {
        first
            .entry(node)
            .or_insert_with(|| Type::resolve(term, substitution));
    }
    first
        .into_iter()
        .filter_map(|(node, ty)| ty.map(|ty| (node, ty)))
        .collect()
}

fn reachable<'r, 'g>(
    body: &CheckedBody<'r, 'g>,
) -> Result<Vec<(usize, &'r Block<'g>)>, BackendError> {
    let mir = body.mir();
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    let mut pending = vec![mir.entry];
    while let Some(at) = pending.pop() {
        if !seen.insert(at) {
            continue;
        }
        let block = mir
            .blocks
            .get(at)
            .ok_or_else(|| BackendError::internal("a block that is not in the body"))?;
        order.push((at, block));
        if matches!(block.operation, Operation::Panic { .. }) {
            continue;
        }
        match block.terminator {
            Terminator::Goto(next) => pending.push(next),
            Terminator::Branch { yes, no } => {
                pending.push(no);
                pending.push(yes);
            }
            Terminator::BranchOn { yes, no, .. } => {
                pending.push(no);
                pending.push(yes);
            }
            Terminator::Return | Terminator::FinishStartup | Terminator::FinishExpectation => {}
        }
    }
    Ok(order)
}

fn callees(
    graph: &Graph,
    facts: &Facts<'_, '_>,
    bodies: &BTreeMap<Body, &CheckedBody<'_, '_>>,
    instance: &Instance<Body>,
) -> Result<Vec<Instance<Body>>, BackendError> {
    let body = bodies
        .get(&instance.body)
        .ok_or_else(|| BackendError::internal("a reached body the program does not carry"))?;
    let slots = body.mir().slot_index();
    let mut callees = Vec::new();
    for (_, block) in reachable(body)? {
        if let Operation::Call {
            callee: id,
            arguments,
            ..
        } = &block.operation
        {
            if facts.bridge(id).is_some() {
                continue;
            }
            let callee = Body::Declaration(Declared(DeclarationId::clone(id)));
            if !bodies.contains_key(&callee) {
                return Err(BackendError::internal(
                    "a called body the program does not carry",
                ));
            }
            let module = syntax::module(graph, block.site.module)?;
            let argument_types = arguments
                .iter()
                .map(|argument| facts.place_type(&slots, argument, &instance.substitution))
                .collect::<Result<Vec<_>, _>>()?;
            let substitution = facts.substitution(
                facts.call(module, block.site.node)?,
                id,
                &instance.substitution,
                &argument_types,
                block.site,
            )?;
            callees.push(Instance {
                body: callee,
                substitution,
            });
        }
    }
    Ok(callees)
}

fn encode(path: &str) -> String {
    path.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-' | b'.' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02x}"),
        })
        .collect()
}

fn symbol(id: &DeclarationId, substitution: &[Type]) -> String {
    format!(
        "rill.{}.{}.{}.{}{}",
        origin_tag(id.module.origin),
        encode(&id.module.path),
        id.start,
        kind_tag(id.kind),
        mono::suffix(substitution)
    )
}

enum Entry {
    Program,
    Tests(Vec<Body>),
}

pub(crate) fn emit_object(
    graph: &Graph,
    typed: &TypedReport<'_>,
    program: &CompilableProgram<'_, '_>,
    stack_size: u64,
    object: &Path,
) -> Result<(), BackendError> {
    let mut bodies = BTreeMap::new();
    bodies.insert(Body::Startup, program.startup());
    for body in program.functions() {
        bodies.insert(body_key(body), body);
    }
    emit(
        graph,
        typed,
        &bodies,
        &BTreeMap::new(),
        &Entry::Program,
        stack_size,
        object,
    )
}

pub(crate) fn emit_test_object(
    graph: &Graph,
    typed: &TypedReport<'_>,
    program: &TestProgram<'_, '_>,
    stack_size: u64,
    object: &Path,
) -> Result<(), BackendError> {
    let mut bodies = BTreeMap::new();
    let mut order = Vec::new();
    let mut comparisons = BTreeMap::new();
    for expectation in program.expectations() {
        let key = body_key(expectation.body());
        order.push(key.clone());
        if let Some(comparison) = expectation.comparison() {
            comparisons.insert(key.clone(), comparison.site());
        }
        bodies.insert(key, expectation.body());
    }
    for body in program.functions() {
        bodies.insert(body_key(body), body);
    }
    emit(
        graph,
        typed,
        &bodies,
        &comparisons,
        &Entry::Tests(order),
        stack_size,
        object,
    )
}

fn emit(
    graph: &Graph,
    typed: &TypedReport<'_>,
    bodies: &BTreeMap<Body, &CheckedBody<'_, '_>>,
    comparisons: &BTreeMap<Body, NodeId>,
    entry: &Entry,
    stack_size: u64,
    object: &Path,
) -> Result<(), BackendError> {
    let facts = Facts::new(graph, typed);
    let roots = match entry {
        Entry::Program => vec![Body::Startup],
        Entry::Tests(order) => order.clone(),
    };
    let instances = mono::collect(roots, |instance| callees(graph, &facts, bodies, instance))?;

    Target::initialize_native(&InitializationConfig::default()).map_err(BackendError::Target)?;
    let triple = TargetMachine::get_default_triple();
    let target =
        Target::from_triple(&triple).map_err(|error| BackendError::Target(error.to_string()))?;
    let machine = target
        .create_target_machine(
            &triple,
            "generic",
            "",
            OptimizationLevel::None,
            RelocMode::PIC,
            CodeModel::Default,
        )
        .ok_or_else(|| BackendError::Target("no target machine for the host".into()))?;

    let context = Context::create();
    let module = context.create_module("rill");
    module.set_triple(&triple);
    let layout = machine.get_target_data();
    module.set_data_layout(&layout.get_data_layout());
    let mut emitter = Emitter {
        graph,
        facts,
        context: &context,
        module,
        builder: context.create_builder(),
        word: context.ptr_sized_int_type(&layout, None),
        pointer: context.ptr_type(AddressSpace::default()),
        literals: BTreeMap::new(),
        functions: BTreeMap::new(),
    };
    for instance in &instances {
        emitter.declare(instance)?;
    }
    for instance in &instances {
        let body = bodies
            .get(&instance.body)
            .ok_or_else(|| BackendError::internal("an instance without a body"))?;
        let comparison = comparisons.get(&instance.body).copied();
        emitter.lower(instance, body, comparison)?;
    }
    match entry {
        Entry::Program => emitter.define_startup_cleanup()?,
        Entry::Tests(order) => emitter.define_test_table(order)?,
    }

    let int64 = emitter.context.i64_type();
    let constant = emitter.module.add_global(int64, None, "rill_stack_size");
    constant.set_initializer(&int64.const_int(stack_size, false));
    constant.set_constant(true);

    let probe_attr = emitter
        .context
        .create_string_attribute("probe-stack", "inline-asm");
    for function in emitter.module.get_functions() {
        if function.count_basic_blocks() > 0 {
            function.add_attribute(AttributeLoc::Function, probe_attr);
        }
    }

    emitter
        .module
        .verify()
        .map_err(|error| BackendError::Verifier(error.to_string()))?;
    machine
        .write_to_file(&emitter.module, FileType::Object, object)
        .map_err(|error| BackendError::Target(error.to_string()))
}

struct Emitter<'a, 'g, 'ctx> {
    graph: &'a Graph,
    facts: Facts<'a, 'g>,
    context: &'ctx Context,
    module: LlvmModule<'ctx>,
    builder: Builder<'ctx>,
    word: IntType<'ctx>,
    pointer: PointerType<'ctx>,
    literals: BTreeMap<Vec<u8>, GlobalValue<'ctx>>,
    functions: BTreeMap<Instance<Body>, (FunctionValue<'ctx>, Signature)>,
}

impl<'ctx> Emitter<'_, '_, 'ctx> {
    fn declare(&mut self, instance: &Instance<Body>) -> Result<(), BackendError> {
        let (name, linkage, signature) = match &instance.body {
            Body::Startup => (
                STARTUP.to_owned(),
                None,
                Signature {
                    parameters: Vec::new(),
                    result: None,
                    never: false,
                },
            ),
            Body::Declaration(id) if id.kind == DeclarationKind::Expectation => (
                symbol(id, &instance.substitution),
                Some(Linkage::Internal),
                Signature {
                    parameters: Vec::new(),
                    result: Some(Type::Primitive("bool")),
                    never: false,
                },
            ),
            Body::Declaration(id) => (
                symbol(id, &instance.substitution),
                Some(Linkage::Internal),
                self.facts.signature(id, &instance.substitution)?,
            ),
        };
        let mut parameters: Vec<BasicMetadataTypeEnum<'ctx>> = Vec::new();
        if signature.result.is_some() {
            parameters.push(self.pointer.into());
        }
        for parameter in &signature.parameters {
            match parameter.passing {
                Passing::Text => {
                    parameters.push(self.pointer.into());
                    parameters.push(self.word.into());
                    parameters.push(self.word.into());
                }
                Passing::View => {
                    parameters.push(self.pointer.into());
                    parameters.push(self.word.into());
                }
                Passing::Pointer | Passing::Storage => parameters.push(self.pointer.into()),
                Passing::Scalar(bits) => parameters.push(self.int(bits).into()),
            }
        }
        let function = self.module.add_function(
            &name,
            self.context.void_type().fn_type(&parameters, false),
            linkage,
        );
        if let Some(result) = &signature.result {
            let layout = self.layout(result)?;
            function.add_attribute(AttributeLoc::Param(0), self.sret(&layout));
        }
        self.functions
            .insert(instance.clone(), (function, signature));
        Ok(())
    }

    fn int(&self, bits: u32) -> IntType<'ctx> {
        match bits {
            8 => self.context.i8_type(),
            16 => self.context.i16_type(),
            32 => self.context.i32_type(),
            _ => self.word,
        }
    }

    fn admitted_storage_layout(&self, ty: &Type) -> Result<bool, BackendError> {
        match self.layout(ty)?.repr {
            Repr::Int(_) => Ok(true),
            Repr::Enum { .. } => Ok(true),
            Repr::Text => Ok(self.facts.is_string_or_bytes(ty)),
            Repr::Record(members) => {
                for member in members {
                    if !self.admitted_storage_layout(&member.ty)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn layout(&self, ty: &Type) -> Result<Layout, BackendError> {
        self.facts
            .layout(ty)
            .ok_or_else(|| BackendError::internal(format!("a type {ty} with no layout")))
    }

    fn storage(&self, layout: &Layout) -> ArrayType<'ctx> {
        let (element, count) = match layout.align {
            8.. => (self.context.i64_type(), layout.size.div_ceil(8)),
            4 => (self.context.i32_type(), layout.size / 4),
            2 => (self.context.i16_type(), layout.size / 2),
            _ => (self.context.i8_type(), layout.size),
        };
        element.array_type(u32::try_from(count).unwrap_or(u32::MAX))
    }

    fn sret(&self, layout: &Layout) -> Attribute {
        self.context.create_type_attribute(
            Attribute::get_named_enum_kind_id("sret"),
            self.storage(layout).as_any_type_enum(),
        )
    }

    fn alloca(
        &self,
        frame: &Frame<'ctx>,
        layout: &Layout,
    ) -> Result<PointerValue<'ctx>, BackendError> {
        let resume = self.builder.get_insert_block();
        self.builder.position_at_end(frame.entry);
        let pointer = built(self.builder.build_alloca(self.storage(layout), "slot"));
        if let Some(resume) = resume {
            self.builder.position_at_end(resume);
        }
        pointer
    }

    fn lower(
        &mut self,
        instance: &Instance<Body>,
        body: &CheckedBody<'_, '_>,
        comparison: Option<NodeId>,
    ) -> Result<(), BackendError> {
        let (function, signature) = self
            .functions
            .get(instance)
            .cloned()
            .ok_or_else(|| BackendError::internal("an instance that was never declared"))?;
        let entry = self.context.append_basic_block(function, "entry");
        self.builder.position_at_end(entry);
        let order = reachable(body)?;
        let eligible = self.tail_call_blocks(instance, body, &signature, &order)?;
        let expectation = matches!(&instance.body, Body::Declaration(id) if id.kind == DeclarationKind::Expectation);
        let mut frame = Frame {
            function,
            entry,
            slots: BTreeMap::new(),
            slot_types: slot_types(body.mir(), &instance.substitution),
            substitution: instance.substitution.clone(),
            expectation,
            comparison,
            result: None,
            result_type: signature.result.clone(),
        };
        let mut raw = function.get_param_iter();
        let mut next = || {
            raw.next()
                .ok_or_else(|| BackendError::internal("a missing parameter word"))
        };
        if signature.result.is_some() {
            frame.result = Some(next()?.into_pointer_value());
        }
        let own_storage = !eligible.is_empty()
            && signature
                .parameters
                .iter()
                .any(|parameter| parameter.passing == Passing::Storage);
        for parameter in &signature.parameters {
            let layout = self.layout(&parameter.ty)?;
            let ptr = if parameter.passing == Passing::Storage {
                if own_storage {
                    let own = self.alloca(&frame, &layout)?;
                    self.copy_bytes(own, next()?.into_pointer_value(), layout.size)?;
                    own
                } else {
                    next()?.into_pointer_value()
                }
            } else {
                let ptr = self.alloca(&frame, &layout)?;
                match parameter.passing {
                    Passing::Text => {
                        for index in 0..3 {
                            built(self.builder.build_store(self.field(ptr, index)?, next()?))?;
                        }
                    }
                    Passing::View => {
                        for index in 0..2 {
                            built(self.builder.build_store(self.field(ptr, index)?, next()?))?;
                        }
                    }
                    _ => {
                        built(self.builder.build_store(ptr, next()?))?;
                    }
                }
                ptr
            };
            frame.slots.insert(
                parameter.node,
                Slot {
                    ptr,
                    ty: parameter.ty.clone(),
                    layout,
                },
            );
        }
        let blocks: BTreeMap<usize, BasicBlock<'ctx>> = order
            .iter()
            .map(|(at, _)| {
                (
                    *at,
                    self.context
                        .append_basic_block(function, &format!("mir.{at}")),
                )
            })
            .collect();
        let first = blocks
            .get(&body.mir().entry)
            .copied()
            .ok_or_else(|| BackendError::internal("a body without its entry block"))?;
        for (at, block) in &order {
            let Some(&current) = blocks.get(at) else {
                return Err(BackendError::internal("a block without a label"));
            };
            self.builder.position_at_end(current);
            if eligible.contains(at) {
                self.tail_transfer(&mut frame, block, &signature, first)?;
                continue;
            }
            if let Flow::Diverged = self.operation(&mut frame, block)? {
                continue;
            }
            let target = |at: usize| {
                blocks
                    .get(&at)
                    .copied()
                    .ok_or_else(|| BackendError::internal("a jump to an unreached block"))
            };
            match block.terminator.clone() {
                Terminator::Goto(next) => {
                    built(self.builder.build_unconditional_branch(target(next)?))?;
                }
                Terminator::Branch { yes, no } => {
                    let Operation::TestVariant {
                        operand,
                        path,
                        success,
                    } = &block.operation
                    else {
                        return Err(BackendError::unsupported(
                            block.site,
                            "a branch that is not a variant test",
                        ));
                    };
                    let operand = self.place(&mut frame, operand, block.site)?;
                    let resolved;
                    let tested = match &operand.ty {
                        Type::Reference {
                            mutable: false,
                            referent,
                        } => {
                            let pointer = self.load_pointer(operand.ptr)?;
                            resolved = self.walk_members(
                                Slot {
                                    ptr: pointer,
                                    layout: self.layout(referent)?,
                                    ty: (**referent).clone(),
                                },
                                path.steps(),
                                block.site,
                            )?;
                            &resolved
                        }
                        _ => &operand,
                    };
                    let Repr::Enum { variants, .. } = &tested.layout.repr else {
                        return Err(BackendError::unsupported(
                            block.site,
                            "a test of a non-enum",
                        ));
                    };
                    let index = variants
                        .iter()
                        .position(|variant| variant.declaration == success.ordinal)
                        .ok_or_else(|| {
                            BackendError::internal("a variant the enum does not have")
                        })?;
                    let tag = self.load_tag(tested)?;
                    let expected = tag.get_type().const_int(index as u64, false);
                    let condition = built(self.builder.build_int_compare(
                        IntPredicate::EQ,
                        tag,
                        expected,
                        "variant",
                    ))?;
                    built(self.builder.build_conditional_branch(
                        condition,
                        target(yes)?,
                        target(no)?,
                    ))?;
                }
                Terminator::BranchOn { test, yes, no } => {
                    let operand = self.place(&mut frame, &test, block.site)?;
                    let i8 = self.context.i8_type();
                    let value = built(self.builder.build_load(i8, operand.ptr, "tested"))?;
                    let zero = i8.const_int(0, false);
                    let condition = built(self.builder.build_int_compare(
                        IntPredicate::NE,
                        value.into_int_value(),
                        zero,
                        "bool",
                    ))?;
                    built(self.builder.build_conditional_branch(
                        condition,
                        target(yes)?,
                        target(no)?,
                    ))?;
                }
                Terminator::Return | Terminator::FinishStartup => {
                    built(self.builder.build_return(None))?;
                }
                Terminator::FinishExpectation if frame.expectation => {
                    built(self.builder.build_return(None))?;
                }
                Terminator::FinishExpectation => {
                    return Err(BackendError::unsupported(block.site, "an expectation"));
                }
            }
        }
        self.builder.position_at_end(entry);
        built(self.builder.build_unconditional_branch(first))?;
        Ok(())
    }

    fn tail_call_blocks(
        &self,
        instance: &Instance<Body>,
        body: &CheckedBody<'_, '_>,
        signature: &Signature,
        order: &[(usize, &Block<'_>)],
    ) -> Result<BTreeSet<usize>, BackendError> {
        let mir = body.mir();
        let slots = mir.slot_index();
        let parameter_nodes: Vec<NodeId> = signature
            .parameters
            .iter()
            .map(|parameter| parameter.node)
            .collect();
        let mut eligible = BTreeSet::new();
        for &(at, block) in order {
            let Operation::Call { callee: id, .. } = &block.operation else {
                continue;
            };
            if self.facts.bridge(id).is_some() {
                continue;
            }
            let target_resolver = || self.tail_target(instance, id, block, &slots);
            if tail::is_self_tail_call(
                mir,
                at,
                instance,
                &slots,
                target_resolver,
                &parameter_nodes,
            )? {
                eligible.insert(at);
            }
        }
        Ok(eligible)
    }

    fn tail_target(
        &self,
        instance: &Instance<Body>,
        callee: &DeclarationId,
        block: &Block<'_>,
        slots: &SlotIndex<'_, '_>,
    ) -> Result<Instance<Body>, BackendError> {
        let Operation::Call { arguments, .. } = &block.operation else {
            return Err(BackendError::internal("a block that is not a call"));
        };
        let module = syntax::module(self.graph, block.site.module)?;
        let argument_types = arguments
            .iter()
            .map(|argument| {
                self.facts
                    .place_type(slots, argument, &instance.substitution)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let substitution = self.facts.substitution(
            self.facts.call(module, block.site.node)?,
            callee,
            &instance.substitution,
            &argument_types,
            block.site,
        )?;
        Ok(Instance {
            body: Body::Declaration(Declared(callee.clone())),
            substitution,
        })
    }

    fn tail_transfer(
        &mut self,
        frame: &mut Frame<'ctx>,
        block: &Block<'_>,
        signature: &Signature,
        header: BasicBlock<'ctx>,
    ) -> Result<(), BackendError> {
        let Operation::Call { arguments, .. } = &block.operation else {
            return Err(BackendError::internal("not a call"));
        };
        let site = block.site;
        if arguments.len() != signature.parameters.len() {
            return Err(BackendError::internal(
                "a tail call whose arguments do not match its parameters",
            ));
        }
        let mut staged: Vec<Vec<BasicMetadataValueEnum<'ctx>>> = Vec::new();
        for (argument, parameter) in arguments.iter().zip(&signature.parameters) {
            let slot = self.place(frame, argument, site)?;
            if slot.ty != parameter.ty {
                return Err(BackendError::internal(
                    "an argument of another type than its parameter",
                ));
            }
            let mut values: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
            match parameter.passing {
                Passing::Text => {
                    let (pointer, length) = self.load_view(slot.ptr)?;
                    values.push(pointer.into());
                    values.push(length.into());
                    values.push(self.load_word(self.field(slot.ptr, 2)?)?.into());
                }
                Passing::View => {
                    let (pointer, length) = self.load_view(slot.ptr)?;
                    values.push(pointer.into());
                    values.push(length.into());
                }
                Passing::Pointer => values.push(self.load_pointer(slot.ptr)?.into()),
                Passing::Storage => {
                    let stage = self.alloca(frame, &slot.layout)?;
                    self.copy_bytes(stage, slot.ptr, slot.layout.size)?;
                    values.push(stage.into());
                }
                Passing::Scalar(bits) => {
                    let ty = self.int(bits);
                    values.push(built(self.builder.build_load(ty, slot.ptr, "scalar"))?.into());
                }
            }
            staged.push(values);
        }
        for (values, parameter) in staged.iter().zip(&signature.parameters) {
            let target = frame
                .slots
                .get(&parameter.node)
                .cloned()
                .ok_or_else(|| BackendError::internal("a parameter without a slot"))?;
            let value = |at: usize| match values[at] {
                BasicMetadataValueEnum::IntValue(v) => Ok(v.into()),
                BasicMetadataValueEnum::PointerValue(v) => Ok(v.into()),
                _ => Err(BackendError::internal("an unexpected argument word")),
            };
            let value: inkwell::values::BasicValueEnum<'ctx> = match parameter.passing {
                Passing::Text | Passing::View => {
                    for index in 0..values.len() {
                        let word: inkwell::values::BasicValueEnum<'ctx> = value(index)?;
                        built(
                            self.builder
                                .build_store(self.field(target.ptr, index as u32)?, word),
                        )?;
                    }
                    continue;
                }
                Passing::Storage => {
                    let BasicMetadataValueEnum::PointerValue(stage) = values[0] else {
                        return Err(BackendError::internal("storage without a pointer"));
                    };
                    self.copy_bytes(target.ptr, stage, target.layout.size)?;
                    continue;
                }
                _ => value(0)?,
            };
            built(self.builder.build_store(target.ptr, value))?;
        }
        built(self.builder.build_unconditional_branch(header))?;
        Ok(())
    }

    fn define_startup_cleanup(&self) -> Result<(), BackendError> {
        let function = self.module.add_function(
            STARTUP_CLEANUP,
            self.context.void_type().fn_type(&[], false),
            None,
        );
        self.builder
            .position_at_end(self.context.append_basic_block(function, "entry"));
        built(self.builder.build_return(None))?;
        Ok(())
    }

    fn define_test_table(&self, order: &[Body]) -> Result<(), BackendError> {
        let i8 = self.context.i8_type();
        let wrapper_type = self.context.bool_type().fn_type(&[], false);
        let mut entries = Vec::with_capacity(order.len());
        for (index, body) in order.iter().enumerate() {
            let (expectation, _) = self
                .functions
                .get(&Instance::plain(body.clone()))
                .cloned()
                .ok_or_else(|| BackendError::internal("an expectation that was never declared"))?;
            let wrapper = self.module.add_function(
                &format!("rill.test.{index}"),
                wrapper_type,
                Some(Linkage::Internal),
            );
            wrapper.add_attribute(
                AttributeLoc::Return,
                self.context
                    .create_enum_attribute(Attribute::get_named_enum_kind_id("zeroext"), 0),
            );
            self.builder
                .position_at_end(self.context.append_basic_block(wrapper, "entry"));
            let result = built(self.builder.build_alloca(i8, "result"))?;
            built(self.builder.build_call(expectation, &[result.into()], ""))?;
            let byte = built(self.builder.build_load(i8, result, "boolean"))?.into_int_value();
            let flag = built(self.builder.build_int_compare(
                IntPredicate::NE,
                byte,
                i8.const_zero(),
                "flag",
            ))?;
            built(self.builder.build_return(Some(&flag)))?;
            entries.push(wrapper.as_global_value().as_pointer_value());
        }
        let count = self.context.i64_type();
        let count_global = self.module.add_global(count, None, "rill_test_count");
        count_global.set_initializer(&count.const_int(order.len() as u64, false));
        count_global.set_constant(true);
        let table = self.module.add_global(
            self.pointer.array_type(
                u32::try_from(order.len()).map_err(|_| {
                    BackendError::internal("more expectations than a table can hold")
                })?,
            ),
            None,
            "rill_tests",
        );
        table.set_initializer(&self.pointer.const_array(&entries));
        table.set_constant(true);
        Ok(())
    }

    fn slot(&self, frame: &mut Frame<'ctx>, node: NodeId) -> Result<Slot<'ctx>, BackendError> {
        if let Some(slot) = frame.slots.get(&node) {
            return Ok(slot.clone());
        }
        let ty =
            frame.slot_types.get(&node).cloned().ok_or_else(|| {
                BackendError::internal("a place whose type the MIR does not record")
            })?;
        let layout = self.layout(&ty)?;
        let ptr = self.alloca(frame, &layout)?;
        let slot = Slot { ptr, ty, layout };
        frame.slots.insert(node, slot.clone());
        Ok(slot)
    }

    fn place(
        &self,
        frame: &mut Frame<'ctx>,
        place: &Place<'_>,
        site: Site<'_>,
    ) -> Result<Slot<'ctx>, BackendError> {
        let root = self.slot(frame, place.root.node)?;
        self.walk_members(root, place.path.steps(), site)
    }

    fn walk_members(
        &self,
        start: Slot<'ctx>,
        steps: &[Projection<'_>],
        site: Site<'_>,
    ) -> Result<Slot<'ctx>, BackendError> {
        let mut current = start;
        for step in steps {
            match step {
                Projection::Field(field) => {
                    let Repr::Record(members) = &current.layout.repr else {
                        return Err(BackendError::unsupported(site, "a field of a non-record"));
                    };
                    let member = members
                        .iter()
                        .find(|member| member.declaration == Some(field.id.ordinal))
                        .ok_or_else(|| {
                            BackendError::internal("a field the record does not have")
                        })?;
                    let ptr = self.offset(current.ptr, member.offset)?;
                    let layout = self.layout(&member.ty)?;
                    let ty = member.ty.clone();
                    current = Slot { ptr, layout, ty };
                }
                Projection::VariantPayload { variant, index } => {
                    let Repr::Enum { variants, .. } = &current.layout.repr else {
                        return Err(BackendError::unsupported(
                            site,
                            "a variant payload of a non-enum",
                        ));
                    };
                    let found = variants
                        .iter()
                        .find(|entry| entry.declaration == variant.ordinal)
                        .ok_or_else(|| {
                            BackendError::internal("a variant the enum does not have")
                        })?;
                    let member = found.payload.get(*index).ok_or_else(|| {
                        BackendError::internal("a payload member the variant does not have")
                    })?;
                    let ptr = self.offset(current.ptr, member.offset)?;
                    let layout = self.layout(&member.ty)?;
                    let ty = member.ty.clone();
                    current = Slot { ptr, layout, ty };
                }
                _ => return Err(BackendError::unsupported(site, "a projected place")),
            }
        }
        Ok(current)
    }

    fn offset(
        &self,
        pointer: PointerValue<'ctx>,
        bytes: u64,
    ) -> Result<PointerValue<'ctx>, BackendError> {
        if bytes == 0 {
            return Ok(pointer);
        }
        // SAFETY: every offset comes from a layout of the storage `pointer` addresses.
        unsafe {
            built(self.builder.build_gep(
                self.context.i8_type(),
                pointer,
                &[self.word.const_int(bytes, false)],
                "member",
            ))
        }
    }

    fn operation(
        &mut self,
        frame: &mut Frame<'ctx>,
        block: &Block<'_>,
    ) -> Result<Flow, BackendError> {
        let site = block.site;
        let module = syntax::module(self.graph, site.module)?;
        match &block.operation {
            Operation::None => {}
            Operation::Initialize(place) => {
                let slot = self.place(frame, place, site)?;
                match slot.layout.repr {
                    Repr::Text => {
                        let bytes = self.facts.literal(module, site.node)?.ok_or_else(|| {
                            BackendError::unsupported(
                                site,
                                "an initialization other than a string literal",
                            )
                        })?;
                        self.store_owned_literal(slot.ptr, &bytes)?;
                    }
                    Repr::Int(bits) => {
                        let value: i128 = match self.facts.integer(module, site.node)? {
                            Some(value) => value,
                            None => i128::from(
                                self.facts.boolean(module, site.node)?.ok_or_else(|| {
                                    BackendError::unsupported(
                                        site,
                                        "an initialization other than an integer or a boolean literal",
                                    )
                                })?,
                            ),
                        };
                        let ty = self.int(bits);
                        built(
                            self.builder
                                .build_store(slot.ptr, ty.const_int(value as u64, false)),
                        )?;
                    }
                    Repr::Record(members) => {
                        for member in members {
                            if !self.admitted_storage_layout(&member.ty)? {
                                return Err(BackendError::unsupported(
                                    site,
                                    "an initialization of this type",
                                ));
                            }
                        }
                    }
                    Repr::Enum { .. } => {}
                    _ => {
                        return Err(BackendError::unsupported(
                            site,
                            "an initialization of this type",
                        ));
                    }
                }
            }
            Operation::BorrowStatic { holder, literal } => {
                let bytes = self.facts.literal(module, literal.node)?.ok_or_else(|| {
                    BackendError::unsupported(
                        site,
                        "a static view of something but a string literal",
                    )
                })?;
                let holder = self.place(frame, holder, site)?;
                let pointer = self.literal(&bytes);
                let length = self.word.const_int(bytes.len() as u64, false);
                built(
                    self.builder
                        .build_store(self.field(holder.ptr, 0)?, pointer),
                )?;
                built(self.builder.build_store(self.field(holder.ptr, 1)?, length))?;
            }
            Operation::Borrow {
                source,
                holder,
                exclusive,
            } => {
                let source = self.place(frame, source, site)?;
                let holder = self.place(frame, holder, site)?;
                match (exclusive, &holder.layout.repr) {
                    (false, Repr::View) => {
                        let (pointer, length) = self.load_view(source.ptr)?;
                        built(
                            self.builder
                                .build_store(self.field(holder.ptr, 0)?, pointer),
                        )?;
                        built(self.builder.build_store(self.field(holder.ptr, 1)?, length))?;
                    }
                    (_, Repr::Pointer) => {
                        built(self.builder.build_store(holder.ptr, source.ptr))?;
                    }
                    _ => return Err(BackendError::unsupported(site, "a borrow of this type")),
                }
            }
            Operation::Dereference { from, path, into } => {
                let from = self.place(frame, from, site)?;
                let Type::Reference {
                    mutable: false,
                    referent,
                } = &from.ty
                else {
                    return Err(BackendError::unsupported(
                        site,
                        "a dereference of something but a shared reference",
                    ));
                };
                let pointer = self.load_pointer(from.ptr)?;
                let layout = self.layout(referent)?;
                let walked = self.walk_members(
                    Slot {
                        ptr: pointer,
                        layout,
                        ty: (**referent).clone(),
                    },
                    path.steps(),
                    site,
                )?;
                if let Some(into) = into {
                    let into = self.place(frame, into, site)?;
                    if walked.ty != into.ty {
                        return Err(BackendError::unsupported(
                            site,
                            "a dereference between places of different types",
                        ));
                    }
                    self.copy_bytes(into.ptr, walked.ptr, into.layout.size)?;
                }
            }
            Operation::Reborrow {
                parent,
                holder,
                exclusive: true,
            } => {
                let parent = self.place(frame, parent, site)?;
                let holder = self.place(frame, holder, site)?;
                let cell = self.load_pointer(parent.ptr)?;
                built(self.builder.build_store(holder.ptr, cell))?;
            }
            Operation::AppendText { target, text } => {
                let target = self.place(frame, target, site)?;
                let text = self.place(frame, text, site)?;
                let cell = self.load_pointer(target.ptr)?;
                let (pointer, length) = self.load_view(text.ptr)?;
                self.append_text(cell, pointer, length)?;
            }
            Operation::Copy {
                from,
                into: Some(into),
            } => {
                let from = self.place(frame, from, site)?;
                let into = self.place(frame, into, site)?;
                if from.ty != into.ty {
                    return Err(BackendError::unsupported(
                        site,
                        "a copy between places of different types",
                    ));
                }
                if matches!(into.layout.repr, Repr::Text) {
                    return Err(BackendError::unsupported(site, "a copy of an owned string"));
                }
                self.copy_bytes(into.ptr, from.ptr, into.layout.size)?;
            }
            Operation::Copy { into: None, .. } => {}
            Operation::Move {
                from,
                into: Some(into),
            } => {
                let from = self.place(frame, from, site)?;
                let into = self.place(frame, into, site)?;
                if from.ty != into.ty {
                    return Err(BackendError::unsupported(
                        site,
                        "a move between places of different types",
                    ));
                }
                self.copy_bytes(into.ptr, from.ptr, into.layout.size)?;
            }
            Operation::Install { target, incoming } => {
                let (target, incoming) = (
                    self.place(frame, target, site)?,
                    self.place(frame, incoming, site)?,
                );
                match incoming.layout.repr {
                    Repr::Int(bits) => {
                        let ty = self.int(bits);
                        let value = built(self.builder.build_load(ty, incoming.ptr, "install"))?;
                        built(self.builder.build_store(target.ptr, value))?;
                    }
                    Repr::Record(_) | Repr::Enum { .. } => {
                        if target.ty != incoming.ty {
                            return Err(BackendError::unsupported(
                                site,
                                "an installation of this type",
                            ));
                        }
                        self.copy_bytes(target.ptr, incoming.ptr, target.layout.size)?;
                    }
                    Repr::Text => {
                        if target.ty != incoming.ty {
                            return Err(BackendError::unsupported(
                                site,
                                "an installation of this type",
                            ));
                        }
                        self.copy_bytes(target.ptr, incoming.ptr, target.layout.size)?;
                    }
                    _ => {
                        return Err(BackendError::unsupported(
                            site,
                            "an installation of this type",
                        ));
                    }
                }
            }
            Operation::Call {
                callee,
                arguments,
                into,
            } => return self.call(frame, block, callee, arguments, into.as_ref()),
            Operation::WriteLine { text } => {
                let text = self.place(frame, text, site)?;
                let (pointer, length) = self.load_view(text.ptr)?;
                self.call_runtime(
                    "rill_rt_write_line",
                    self.context
                        .void_type()
                        .fn_type(&[self.pointer.into(), self.word.into()], false),
                    &[pointer.into(), length.into()],
                )?;
            }
            Operation::Panic { message } => {
                let message = self.place(frame, message, site)?;
                let (pointer, length) = self.load_view(message.ptr)?;
                self.panic_with(pointer, length)?;
                return Ok(Flow::Diverged);
            }
            Operation::CheckedI32Add { left, right, into } => {
                let (left, right, into) = (
                    self.place(frame, left, site)?,
                    self.place(frame, right, site)?,
                    self.place(frame, into, site)?,
                );
                let i32 = self.context.i32_type();
                let left = built(self.builder.build_load(i32, left.ptr, "left"))?;
                let right = built(self.builder.build_load(i32, right.ptr, "right"))?;
                let add = Intrinsic::find("llvm.sadd.with.overflow")
                    .and_then(|intrinsic| intrinsic.get_declaration(&self.module, &[i32.into()]))
                    .ok_or_else(|| BackendError::internal("no checked addition intrinsic"))?;
                let ValueKind::Basic(pair) = built(self.builder.build_call(
                    add,
                    &[left.into(), right.into()],
                    "checked",
                ))?
                .try_as_basic_value() else {
                    return Err(BackendError::internal(
                        "a checked addition returned no pair",
                    ));
                };
                let pair = pair.into_struct_value();
                let sum = built(self.builder.build_extract_value(pair, 0, "sum"))?;
                let overflowed = built(self.builder.build_extract_value(pair, 1, "overflowed"))?;
                let overflow = self
                    .context
                    .append_basic_block(frame.function, "add.overflow");
                let fits = self.context.append_basic_block(frame.function, "add.fits");
                built(self.builder.build_conditional_branch(
                    overflowed.into_int_value(),
                    overflow,
                    fits,
                ))?;
                self.builder.position_at_end(overflow);
                let message = OVERFLOW_MESSAGE.as_bytes();
                let pointer = self.literal(message);
                let length = self.word.const_int(message.len() as u64, false);
                self.panic_with(pointer, length)?;
                self.builder.position_at_end(fits);
                built(self.builder.build_store(into.ptr, sum))?;
            }
            Operation::CheckedI32Sub { left, right, into } => {
                let (left, right, into) = (
                    self.place(frame, left, site)?,
                    self.place(frame, right, site)?,
                    self.place(frame, into, site)?,
                );
                let i32 = self.context.i32_type();
                let left = built(self.builder.build_load(i32, left.ptr, "left"))?;
                let right = built(self.builder.build_load(i32, right.ptr, "right"))?;
                let sub = Intrinsic::find("llvm.ssub.with.overflow")
                    .and_then(|intrinsic| intrinsic.get_declaration(&self.module, &[i32.into()]))
                    .ok_or_else(|| BackendError::internal("no checked subtraction intrinsic"))?;
                let ValueKind::Basic(pair) = built(self.builder.build_call(
                    sub,
                    &[left.into(), right.into()],
                    "checked",
                ))?
                .try_as_basic_value() else {
                    return Err(BackendError::internal(
                        "a checked subtraction returned no pair",
                    ));
                };
                let pair = pair.into_struct_value();
                let diff = built(self.builder.build_extract_value(pair, 0, "diff"))?;
                let overflowed = built(self.builder.build_extract_value(pair, 1, "overflowed"))?;
                let overflow = self
                    .context
                    .append_basic_block(frame.function, "sub.overflow");
                let fits = self.context.append_basic_block(frame.function, "sub.fits");
                built(self.builder.build_conditional_branch(
                    overflowed.into_int_value(),
                    overflow,
                    fits,
                ))?;
                self.builder.position_at_end(overflow);
                self.panic_with_message(SUBTRACT_OVERFLOW_MESSAGE)?;
                self.builder.position_at_end(fits);
                built(self.builder.build_store(into.ptr, diff))?;
            }
            Operation::CheckedI32Multiply {
                left,
                literal,
                into,
            } => {
                let (left, into) = (
                    self.place(frame, left, site)?,
                    self.place(frame, into, site)?,
                );
                let i32 = self.context.i32_type();
                let left = built(self.builder.build_load(i32, left.ptr, "left"))?;
                let right = i32.const_int(*literal as u64, false);
                let mul = Intrinsic::find("llvm.smul.with.overflow")
                    .and_then(|intrinsic| intrinsic.get_declaration(&self.module, &[i32.into()]))
                    .ok_or_else(|| BackendError::internal("no checked multiplication intrinsic"))?;
                let ValueKind::Basic(pair) = built(self.builder.build_call(
                    mul,
                    &[left.into(), right.into()],
                    "checked",
                ))?
                .try_as_basic_value() else {
                    return Err(BackendError::internal(
                        "a checked multiplication returned no pair",
                    ));
                };
                let pair = pair.into_struct_value();
                let product = built(self.builder.build_extract_value(pair, 0, "product"))?;
                let overflowed = built(self.builder.build_extract_value(pair, 1, "overflowed"))?;
                let overflow = self
                    .context
                    .append_basic_block(frame.function, "mul.overflow");
                let fits = self.context.append_basic_block(frame.function, "mul.fits");
                built(self.builder.build_conditional_branch(
                    overflowed.into_int_value(),
                    overflow,
                    fits,
                ))?;
                self.builder.position_at_end(overflow);
                self.panic_with_message(MULTIPLY_OVERFLOW_MESSAGE)?;
                self.builder.position_at_end(fits);
                built(self.builder.build_store(into.ptr, product))?;
            }
            Operation::CheckedI32Mul { left, right, into } => {
                let (left, right, into) = (
                    self.place(frame, left, site)?,
                    self.place(frame, right, site)?,
                    self.place(frame, into, site)?,
                );
                let i32 = self.context.i32_type();
                let left = built(self.builder.build_load(i32, left.ptr, "left"))?;
                let right = built(self.builder.build_load(i32, right.ptr, "right"))?;
                let mul = Intrinsic::find("llvm.smul.with.overflow")
                    .and_then(|intrinsic| intrinsic.get_declaration(&self.module, &[i32.into()]))
                    .ok_or_else(|| BackendError::internal("no checked multiplication intrinsic"))?;
                let ValueKind::Basic(pair) = built(self.builder.build_call(
                    mul,
                    &[left.into(), right.into()],
                    "checked",
                ))?
                .try_as_basic_value() else {
                    return Err(BackendError::internal(
                        "a checked multiplication returned no pair",
                    ));
                };
                let pair = pair.into_struct_value();
                let product = built(self.builder.build_extract_value(pair, 0, "product"))?;
                let overflowed = built(self.builder.build_extract_value(pair, 1, "overflowed"))?;
                let overflow = self
                    .context
                    .append_basic_block(frame.function, "mul.checked.overflow");
                let fits = self
                    .context
                    .append_basic_block(frame.function, "mul.checked.fits");
                built(self.builder.build_conditional_branch(
                    overflowed.into_int_value(),
                    overflow,
                    fits,
                ))?;
                self.builder.position_at_end(overflow);
                self.panic_with_message(MULTIPLY_OVERFLOW_MESSAGE)?;
                self.builder.position_at_end(fits);
                built(self.builder.build_store(into.ptr, product))?;
            }
            Operation::CheckedI32Div { left, right, into } => {
                let (left, right, into) = (
                    self.place(frame, left, site)?,
                    self.place(frame, right, site)?,
                    self.place(frame, into, site)?,
                );
                let i32 = self.context.i32_type();
                let left = built(self.builder.build_load(i32, left.ptr, "left"))?;
                let right = built(self.builder.build_load(i32, right.ptr, "right"))?;
                let zero = i32.const_int(0, false);
                let one = i32.const_int(1, false);
                let minus_one = built(self.builder.build_int_neg(one, "minus.one"))?;
                let minimum = i32.const_int(u64::from(i32::MIN.unsigned_abs()), false);
                let zero_block = self.context.append_basic_block(frame.function, "div.zero");
                let guard = self.context.append_basic_block(frame.function, "div.guard");
                let trap = self.context.append_basic_block(frame.function, "div.trap");
                let compute = self
                    .context
                    .append_basic_block(frame.function, "div.compute");
                let is_zero = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    right.into_int_value(),
                    zero,
                    "is.zero",
                ))?;
                built(
                    self.builder
                        .build_conditional_branch(is_zero, zero_block, guard),
                )?;
                self.builder.position_at_end(zero_block);
                self.panic_with_message(DIVIDE_BY_ZERO_MESSAGE)?;
                self.builder.position_at_end(guard);
                let is_min = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    left.into_int_value(),
                    minimum,
                    "is.min",
                ))?;
                let is_minus_one = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    right.into_int_value(),
                    minus_one,
                    "is.minus.one",
                ))?;
                let both = built(self.builder.build_and(
                    is_min,
                    is_minus_one,
                    "min.over.minus.one",
                ))?;
                built(self.builder.build_conditional_branch(both, trap, compute))?;
                self.builder.position_at_end(trap);
                self.panic_with_message(DIVIDE_OVERFLOW_MESSAGE)?;
                self.builder.position_at_end(compute);
                let quotient = built(self.builder.build_int_signed_div(
                    left.into_int_value(),
                    right.into_int_value(),
                    "quotient",
                ))?;
                built(self.builder.build_store(into.ptr, quotient))?;
            }
            Operation::CheckedI32Rem { left, right, into } => {
                let (left, right, into) = (
                    self.place(frame, left, site)?,
                    self.place(frame, right, site)?,
                    self.place(frame, into, site)?,
                );
                let i32 = self.context.i32_type();
                let left = built(self.builder.build_load(i32, left.ptr, "left"))?;
                let right = built(self.builder.build_load(i32, right.ptr, "right"))?;
                let zero = i32.const_int(0, false);
                let one = i32.const_int(1, false);
                let minus_one = built(self.builder.build_int_neg(one, "minus.one"))?;
                let minimum = i32.const_int(u64::from(i32::MIN.unsigned_abs()), false);
                let zero_block = self.context.append_basic_block(frame.function, "rem.zero");
                let guard = self.context.append_basic_block(frame.function, "rem.guard");
                let trap = self.context.append_basic_block(frame.function, "rem.trap");
                let compute = self
                    .context
                    .append_basic_block(frame.function, "rem.compute");
                let is_zero = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    right.into_int_value(),
                    zero,
                    "is.zero",
                ))?;
                built(
                    self.builder
                        .build_conditional_branch(is_zero, zero_block, guard),
                )?;
                self.builder.position_at_end(zero_block);
                self.panic_with_message(REMAINDER_BY_ZERO_MESSAGE)?;
                self.builder.position_at_end(guard);
                let is_min = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    left.into_int_value(),
                    minimum,
                    "is.min",
                ))?;
                let is_minus_one = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    right.into_int_value(),
                    minus_one,
                    "is.minus.one",
                ))?;
                let both = built(self.builder.build_and(
                    is_min,
                    is_minus_one,
                    "min.over.minus.one",
                ))?;
                built(self.builder.build_conditional_branch(both, trap, compute))?;
                self.builder.position_at_end(trap);
                self.panic_with_message(REMAINDER_OVERFLOW_MESSAGE)?;
                self.builder.position_at_end(compute);
                let remainder = built(self.builder.build_int_signed_rem(
                    left.into_int_value(),
                    right.into_int_value(),
                    "remainder",
                ))?;
                built(self.builder.build_store(into.ptr, remainder))?;
            }
            Operation::NegateI32 { operand, into } => {
                let (operand, into) = (
                    self.place(frame, operand, site)?,
                    self.place(frame, into, site)?,
                );
                let i32 = self.context.i32_type();
                let value = built(self.builder.build_load(i32, operand.ptr, "operand"))?;
                let zero = i32.const_int(0, false);
                let sub = Intrinsic::find("llvm.ssub.with.overflow")
                    .and_then(|intrinsic| intrinsic.get_declaration(&self.module, &[i32.into()]))
                    .ok_or_else(|| BackendError::internal("no checked subtraction intrinsic"))?;
                let ValueKind::Basic(pair) = built(self.builder.build_call(
                    sub,
                    &[zero.into(), value.into()],
                    "checked",
                ))?
                .try_as_basic_value() else {
                    return Err(BackendError::internal(
                        "a checked subtraction returned no pair",
                    ));
                };
                let pair = pair.into_struct_value();
                let diff = built(self.builder.build_extract_value(pair, 0, "diff"))?;
                let overflowed = built(self.builder.build_extract_value(pair, 1, "overflowed"))?;
                let overflow = self
                    .context
                    .append_basic_block(frame.function, "neg.overflow");
                let fits = self.context.append_basic_block(frame.function, "neg.fits");
                built(self.builder.build_conditional_branch(
                    overflowed.into_int_value(),
                    overflow,
                    fits,
                ))?;
                self.builder.position_at_end(overflow);
                self.panic_with_message(NEGATE_OVERFLOW_MESSAGE)?;
                self.builder.position_at_end(fits);
                built(self.builder.build_store(into.ptr, diff))?;
            }
            Operation::NotBool { operand, into } => {
                let (operand, into) = (
                    self.place(frame, operand, site)?,
                    self.place(frame, into, site)?,
                );
                let i8 = self.context.i8_type();
                let value = built(self.builder.build_load(i8, operand.ptr, "operand"))?;
                let zero = i8.const_int(0, false);
                let reversed = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    value.into_int_value(),
                    zero,
                    "not",
                ))?;
                let byte = built(self.builder.build_int_z_extend(
                    reversed,
                    self.context.i8_type(),
                    "boolean",
                ))?;
                built(self.builder.build_store(into.ptr, byte))?;
            }
            Operation::EqualI32 { left, right, into } => {
                let reports = frame.comparison == Some(site.node);
                let (left, right, into) = (
                    self.place(frame, left, site)?,
                    self.place(frame, right, site)?,
                    self.place(frame, into, site)?,
                );
                let bool_operand = matches!(left.ty, Type::Primitive("bool"));
                let (left, right) = if bool_operand {
                    let i8 = self.context.i8_type();
                    (
                        built(self.builder.build_load(i8, left.ptr, "left"))?.into_int_value(),
                        built(self.builder.build_load(i8, right.ptr, "right"))?.into_int_value(),
                    )
                } else {
                    let i32 = self.context.i32_type();
                    (
                        built(self.builder.build_load(i32, left.ptr, "left"))?.into_int_value(),
                        built(self.builder.build_load(i32, right.ptr, "right"))?.into_int_value(),
                    )
                };
                if reports {
                    self.report_test_operands(left, right, bool_operand)?;
                }
                let equal =
                    built(
                        self.builder
                            .build_int_compare(IntPredicate::EQ, left, right, "equal"),
                    )?;
                let byte = built(self.builder.build_int_z_extend(
                    equal,
                    self.context.i8_type(),
                    "boolean",
                ))?;
                built(self.builder.build_store(into.ptr, byte))?;
            }
            Operation::NotEqualI32 { left, right, into } => {
                let reports = frame.comparison == Some(site.node);
                let (left, right, into) = (
                    self.place(frame, left, site)?,
                    self.place(frame, right, site)?,
                    self.place(frame, into, site)?,
                );
                let bool_operand = matches!(left.ty, Type::Primitive("bool"));
                let (left, right) = if bool_operand {
                    let i8 = self.context.i8_type();
                    (
                        built(self.builder.build_load(i8, left.ptr, "left"))?.into_int_value(),
                        built(self.builder.build_load(i8, right.ptr, "right"))?.into_int_value(),
                    )
                } else {
                    let i32 = self.context.i32_type();
                    (
                        built(self.builder.build_load(i32, left.ptr, "left"))?.into_int_value(),
                        built(self.builder.build_load(i32, right.ptr, "right"))?.into_int_value(),
                    )
                };
                if reports {
                    self.report_test_operands(left, right, bool_operand)?;
                }
                let compared =
                    built(
                        self.builder
                            .build_int_compare(IntPredicate::NE, left, right, "ne"),
                    )?;
                let byte = built(self.builder.build_int_z_extend(
                    compared,
                    self.context.i8_type(),
                    "boolean",
                ))?;
                built(self.builder.build_store(into.ptr, byte))?;
            }
            Operation::LessI32 { left, right, into } => {
                self.compare_i32_order(frame, site, left, right, into, (IntPredicate::SLT, "lt"))?;
            }
            Operation::LessEqI32 { left, right, into } => {
                self.compare_i32_order(frame, site, left, right, into, (IntPredicate::SLE, "le"))?;
            }
            Operation::GreaterI32 { left, right, into } => {
                self.compare_i32_order(frame, site, left, right, into, (IntPredicate::SGT, "gt"))?;
            }
            Operation::GreaterEqI32 { left, right, into } => {
                self.compare_i32_order(frame, site, left, right, into, (IntPredicate::SGE, "ge"))?;
            }
            Operation::Drop(place) => self.drop_place(frame, place, site)?,
            Operation::Cleanup(actions) => {
                for action in actions {
                    match action {
                        Cleanup::EndStorage(_) => {}
                        Cleanup::Drop(place)
                        | Cleanup::DisposeListText { operand: place, .. }
                        | Cleanup::DisposeList { operand: place, .. } => {
                            self.drop_place(frame, place, site)?;
                        }
                        _ => return Err(BackendError::unsupported(site, "this cleanup action")),
                    }
                }
            }
            Operation::TestVariant { .. } => {}
            Operation::ConstructVariant {
                variant,
                payload,
                into,
            } => {
                let into = self.place(frame, into, site)?;
                let Repr::Enum { variants, .. } = &into.layout.repr else {
                    return Err(BackendError::unsupported(
                        site,
                        "a construction of a non-enum",
                    ));
                };
                let index = variants
                    .iter()
                    .position(|entry| entry.declaration == variant.ordinal)
                    .ok_or_else(|| BackendError::internal("a variant the enum does not have"))?;
                match (payload, variants[index].payload.first()) {
                    (Some(source), Some(member)) => {
                        let source = self.place(frame, source, site)?;
                        if source.ty == into.ty {
                            self.copy_bytes(into.ptr, source.ptr, into.layout.size)?;
                        } else {
                            let offset = self.offset(into.ptr, member.offset)?;
                            self.copy_bytes(offset, source.ptr, source.layout.size)?;
                        }
                        self.store_tag(into.ptr, index as u64)?;
                    }
                    (None, None) => self.store_tag(into.ptr, index as u64)?,
                    (None, Some(_)) | (Some(_), None) => {
                        return Err(BackendError::internal(
                            "a variant construction without its payload",
                        ));
                    }
                }
            }
            Operation::TakeOptionPayload { operand, into } => {
                self.take_payload(frame, operand, Some(into), site)?;
            }
            Operation::TakeVariantPayload {
                operand,
                variant,
                into,
                release,
            } => {
                let operand = self.place(frame, operand, site)?;
                let Repr::Enum { variants, .. } = &operand.layout.repr else {
                    return Err(BackendError::unsupported(site, "a payload of a non-enum"));
                };
                let index = variants
                    .iter()
                    .position(|entry| entry.declaration == variant.ordinal)
                    .ok_or_else(|| BackendError::internal("a variant the enum does not have"))?;
                for (member_index, place) in into {
                    let member = variants[index].payload.get(*member_index).ok_or_else(|| {
                        BackendError::internal("a member the variant does not have")
                    })?;
                    let target = self.place(frame, place, site)?;
                    if target.ty != member.ty {
                        return Err(BackendError::unsupported(
                            site,
                            "a payload moved into a place of another type",
                        ));
                    }
                    let from = self.offset(operand.ptr, member.offset)?;
                    self.copy_bytes(target.ptr, from, target.layout.size)?;
                }
                for member_index in release.iter().rev() {
                    let member = variants[index].payload.get(*member_index).ok_or_else(|| {
                        BackendError::internal("a member the variant does not have")
                    })?;
                    let glue = self.drop_glue(&member.ty, site)?.ok_or_else(|| {
                        BackendError::internal("an owned member with no drop glue")
                    })?;
                    let address = self.offset(operand.ptr, member.offset)?;
                    built(self.builder.build_call(glue, &[address.into()], ""))?;
                }
            }
            Operation::TakeResultSuccess { operand, into } => {
                self.take_payload(frame, operand, into.as_ref(), site)?;
            }
            Operation::Export(place) => {
                let from = self.place(frame, place, site)?;
                let into = frame.result.ok_or_else(|| {
                    BackendError::internal("an export from a body with no result")
                })?;
                if frame.result_type.as_ref() != Some(&from.ty) {
                    return Err(BackendError::unsupported(
                        site,
                        "an export of another type than the function's result",
                    ));
                }
                self.copy_bytes(into, from.ptr, from.layout.size)?;
            }
            _ => {
                return Err(BackendError::unsupported(
                    site,
                    "an operation with no lowering yet",
                ));
            }
        }
        Ok(Flow::Continue)
    }

    fn panic_with(
        &self,
        pointer: PointerValue<'ctx>,
        length: IntValue<'ctx>,
    ) -> Result<(), BackendError> {
        let function = self.runtime(
            "rill_rt_panic",
            self.context
                .void_type()
                .fn_type(&[self.pointer.into(), self.word.into()], false),
        );
        function.add_attribute(
            AttributeLoc::Function,
            self.context
                .create_enum_attribute(Attribute::get_named_enum_kind_id("noreturn"), 0),
        );
        built(
            self.builder
                .build_call(function, &[pointer.into(), length.into()], ""),
        )?;
        built(self.builder.build_unreachable())?;
        Ok(())
    }

    fn panic_with_message(&mut self, message: &str) -> Result<(), BackendError> {
        let bytes = message.as_bytes();
        let pointer = self.literal(bytes);
        let length = self.word.const_int(bytes.len() as u64, false);
        self.panic_with(pointer, length)
    }

    fn compare_i32_order(
        &self,
        frame: &mut Frame<'ctx>,
        site: Site<'_>,
        left: &Place<'_>,
        right: &Place<'_>,
        into: &Place<'_>,
        (predicate, name): (IntPredicate, &'static str),
    ) -> Result<(), BackendError> {
        let (left, right, into) = (
            self.place(frame, left, site)?,
            self.place(frame, right, site)?,
            self.place(frame, into, site)?,
        );
        let i32 = self.context.i32_type();
        let left = built(self.builder.build_load(i32, left.ptr, "left"))?.into_int_value();
        let right = built(self.builder.build_load(i32, right.ptr, "right"))?.into_int_value();
        if frame.comparison == Some(site.node) {
            self.report_test_operands(left, right, false)?;
        }
        let compared = built(self.builder.build_int_compare(predicate, left, right, name))?;
        let byte = built(self.builder.build_int_z_extend(
            compared,
            self.context.i8_type(),
            "boolean",
        ))?;
        built(self.builder.build_store(into.ptr, byte))?;
        Ok(())
    }

    fn report_test_operands(
        &self,
        left: IntValue<'ctx>,
        right: IntValue<'ctx>,
        bool_operand: bool,
    ) -> Result<(), BackendError> {
        let value_type = if bool_operand {
            self.context.i8_type()
        } else {
            self.context.i32_type()
        };
        let name = if bool_operand {
            TEST_OPERAND_BOOL
        } else {
            TEST_OPERAND_I32
        };
        let report = self
            .context
            .void_type()
            .fn_type(&[self.context.i32_type().into(), value_type.into()], false);
        let side = |side: u64| self.context.i32_type().const_int(side, false);
        self.call_runtime(name, report, &[side(LEFT_SIDE).into(), left.into()])?;
        self.call_runtime(name, report, &[side(RIGHT_SIDE).into(), right.into()])?;
        Ok(())
    }

    fn take_payload(
        &self,
        frame: &mut Frame<'ctx>,
        operand: &Place<'_>,
        into: Option<&Place<'_>>,
        site: Site<'_>,
    ) -> Result<(), BackendError> {
        let operand = self.place(frame, operand, site)?;
        let Some(into) = into else {
            return Ok(());
        };
        let Repr::Enum { variants, .. } = &operand.layout.repr else {
            return Err(BackendError::unsupported(site, "a payload of a non-enum"));
        };
        let member = variants
            .first()
            .and_then(|variant| variant.payload.first())
            .ok_or_else(|| BackendError::internal("a success variant with no payload"))?;
        let into = self.place(frame, into, site)?;
        if into.ty != member.ty {
            return Err(BackendError::unsupported(
                site,
                "a payload moved into a place of another type",
            ));
        }
        let from = self.offset(operand.ptr, member.offset)?;
        self.copy_bytes(into.ptr, from, into.layout.size)
    }

    fn load_tag(&self, slot: &Slot<'ctx>) -> Result<IntValue<'ctx>, BackendError> {
        let Repr::Enum { tag_bits, .. } = slot.layout.repr else {
            return Err(BackendError::internal("a tag of a non-enum"));
        };
        let ty = self.int(tag_bits);
        Ok(built(self.builder.build_load(ty, slot.ptr, "tag"))?.into_int_value())
    }

    fn store_tag(&self, ptr: PointerValue<'ctx>, index: u64) -> Result<(), BackendError> {
        built(
            self.builder
                .build_store(ptr, self.context.i8_type().const_int(index, false)),
        )?;
        Ok(())
    }

    fn copy_bytes(
        &self,
        into: PointerValue<'ctx>,
        from: PointerValue<'ctx>,
        size: u64,
    ) -> Result<(), BackendError> {
        if size > 0 {
            built(
                self.builder
                    .build_memcpy(into, 1, from, 1, self.word.const_int(size, false)),
            )?;
        }
        Ok(())
    }

    fn call(
        &mut self,
        frame: &mut Frame<'ctx>,
        block: &Block<'_>,
        id: &DeclarationId,
        arguments: &[Place<'_>],
        into: Option<&Place<'_>>,
    ) -> Result<Flow, BackendError> {
        let site = block.site;
        let module = syntax::module(self.graph, site.module)?;
        let call = self.facts.call(module, site.node)?;
        if let Some(bridge) = self.facts.bridge(id) {
            self.bridge(frame, block, arguments, into, bridge)?;
            return Ok(Flow::Continue);
        }
        let argument_types = arguments
            .iter()
            .map(|argument| self.place(frame, argument, site).map(|slot| slot.ty))
            .collect::<Result<Vec<_>, _>>()?;
        let callee = Instance {
            body: Body::Declaration(Declared(id.clone())),
            substitution: self.facts.substitution(
                call,
                id,
                &frame.substitution,
                &argument_types,
                site,
            )?,
        };
        let (function, signature) = self
            .functions
            .get(&callee)
            .cloned()
            .ok_or_else(|| BackendError::internal("a callee that was never declared"))?;
        if arguments.len() != signature.parameters.len() {
            return Err(BackendError::unsupported(
                site,
                "a call whose arguments do not match its parameters",
            ));
        }
        let mut words: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
        let mut result = None;
        if let Some(ty) = &signature.result {
            let into = into.ok_or_else(|| {
                BackendError::internal("a call with a result and no place for it")
            })?;
            let slot = self.place(frame, into, site)?;
            if slot.ty != *ty {
                return Err(BackendError::unsupported(
                    site,
                    "a call whose result slot has another type than its callee's result",
                ));
            }
            words.push(slot.ptr.into());
            result = Some(slot.layout);
        }
        for (argument, parameter) in arguments.iter().zip(&signature.parameters) {
            let slot = self.place(frame, argument, site)?;
            if slot.ty != parameter.ty {
                return Err(BackendError::unsupported(
                    site,
                    "an argument of another type than its parameter",
                ));
            }
            match parameter.passing {
                Passing::Text => {
                    let (pointer, length) = self.load_view(slot.ptr)?;
                    words.push(pointer.into());
                    words.push(length.into());
                    words.push(self.load_word(self.field(slot.ptr, 2)?)?.into());
                }
                Passing::View => {
                    let (pointer, length) = self.load_view(slot.ptr)?;
                    words.push(pointer.into());
                    words.push(length.into());
                }
                Passing::Pointer => words.push(self.load_pointer(slot.ptr)?.into()),
                Passing::Storage => words.push(slot.ptr.into()),
                Passing::Scalar(bits) => {
                    let ty = self.int(bits);
                    words.push(built(self.builder.build_load(ty, slot.ptr, "scalar"))?.into());
                }
            }
        }
        let called = built(self.builder.build_call(function, &words, ""))?;
        if let Some(layout) = result {
            called.add_attribute(AttributeLoc::Param(0), self.sret(&layout));
        }
        if signature.never {
            built(self.builder.build_unreachable())?;
            return Ok(Flow::Diverged);
        }
        Ok(Flow::Continue)
    }

    fn bridge(
        &mut self,
        frame: &mut Frame<'ctx>,
        block: &Block<'_>,
        arguments: &[Place<'_>],
        into: Option<&Place<'_>>,
        bridge: Bridge,
    ) -> Result<(), BackendError> {
        let site = block.site;
        let into = into
            .ok_or_else(|| BackendError::internal("a bridge call with no place for its result"))?;
        let result = self.place(frame, into, site)?;
        match bridge {
            Bridge::CaptureInputs => {
                let handle = self.call_pointer(
                    "rill_rt_inputs_capture",
                    self.pointer.fn_type(&[], false),
                    &[],
                )?;
                let failed = built(self.builder.build_is_null(handle, "failed"))?;
                let kind = self.context.i8_type().const_zero();
                self.store_result(frame, &result, handle, failed, kind, site)
            }
            Bridge::DecodeArguments => {
                let [argument] = arguments else {
                    return Err(BackendError::unsupported(
                        site,
                        "decoding with another arity",
                    ));
                };
                let argument = self.place(frame, argument, site)?;
                let Type::Reference { referent, .. } = &argument.ty else {
                    return Err(BackendError::unsupported(site, "decoding a non-reference"));
                };
                let Repr::Record(members) = self.layout(referent)?.repr else {
                    return Err(BackendError::unsupported(site, "decoding a non-record"));
                };
                let [member] = members.as_slice() else {
                    return Err(BackendError::unsupported(
                        site,
                        "decoding a record with fields",
                    ));
                };
                let inputs = self.load_pointer(argument.ptr)?;
                let handle = self.load_pointer(self.offset(inputs, member.offset)?)?;
                let error = self.alloca(
                    frame,
                    &Layout {
                        repr: Repr::Int(8),
                        size: 1,
                        align: 1,
                    },
                )?;
                built(
                    self.builder
                        .build_store(error, self.context.i8_type().const_zero()),
                )?;
                let decoded = self.call_pointer(
                    "rill_rt_args_decode",
                    self.pointer
                        .fn_type(&[self.pointer.into(), self.pointer.into()], false),
                    &[handle.into(), error.into()],
                )?;
                let failed = built(self.builder.build_is_null(decoded, "failed"))?;
                let kind = built(
                    self.builder
                        .build_load(self.context.i8_type(), error, "kind"),
                )?
                .into_int_value();
                self.store_result(frame, &result, decoded, failed, kind, site)
            }
            Bridge::ListLookup => {
                let [list, index] = arguments else {
                    return Err(BackendError::unsupported(
                        site,
                        "a lookup with another arity",
                    ));
                };
                let list = self.place(frame, list, site)?;
                let index = self.place(frame, index, site)?;
                let Type::Reference { referent, .. } = &list.ty else {
                    return Err(BackendError::unsupported(
                        site,
                        "a lookup of a non-reference",
                    ));
                };
                if !self
                    .facts
                    .is_list(referent)
                    .is_some_and(|element| self.facts.is_string_or_bytes(element))
                {
                    return Err(BackendError::unsupported(site, "a lookup in this list"));
                }
                let Repr::Enum { variants, .. } = &result.layout.repr else {
                    return Err(BackendError::unsupported(
                        site,
                        "a lookup with another result",
                    ));
                };
                let some = variants
                    .first()
                    .and_then(|variant| variant.payload.first())
                    .ok_or_else(|| BackendError::internal("a Some with no payload"))?;
                let held = self.load_pointer(list.ptr)?;
                let handle = self.load_pointer(held)?;
                let index = built(self.builder.build_load(self.word, index.ptr, "index"))?;
                let element = self.call_pointer(
                    "rill_rt_list_w24_get",
                    self.pointer
                        .fn_type(&[self.pointer.into(), self.word.into()], false),
                    &[handle.into(), index.into()],
                )?;
                let missing = built(self.builder.build_is_null(element, "missing"))?;
                let found = self
                    .context
                    .append_basic_block(frame.function, "lookup.some");
                let none = self
                    .context
                    .append_basic_block(frame.function, "lookup.none");
                let done = self
                    .context
                    .append_basic_block(frame.function, "lookup.done");
                built(self.builder.build_conditional_branch(missing, none, found))?;
                self.builder.position_at_end(found);
                self.store_tag(result.ptr, 0)?;
                self.copy_bytes(self.offset(result.ptr, some.offset)?, element, 16)?;
                built(self.builder.build_unconditional_branch(done))?;
                self.builder.position_at_end(none);
                self.store_tag(result.ptr, 1)?;
                built(self.builder.build_unconditional_branch(done))?;
                self.builder.position_at_end(done);
                Ok(())
            }
        }
    }

    fn store_result(
        &mut self,
        frame: &Frame<'ctx>,
        result: &Slot<'ctx>,
        handle: PointerValue<'ctx>,
        failed: IntValue<'ctx>,
        kind: IntValue<'ctx>,
        site: Site<'_>,
    ) -> Result<(), BackendError> {
        let Repr::Enum { variants, .. } = &result.layout.repr else {
            return Err(BackendError::unsupported(
                site,
                "a result that is not an enum",
            ));
        };
        let ([ok], [err]) = (
            variants.get(..1).unwrap_or_default(),
            variants.get(1..2).unwrap_or_default(),
        ) else {
            return Err(BackendError::unsupported(
                site,
                "a result with other variants",
            ));
        };
        let (Some(success), Some(failure)) = (ok.payload.first(), err.payload.first()) else {
            return Err(BackendError::unsupported(
                site,
                "a result variant with no payload",
            ));
        };
        let held = match self.layout(&success.ty)?.repr {
            Repr::Pointer => success.offset,
            Repr::Record(members) => match members.as_slice() {
                [only] => success.offset + only.offset,
                _ => {
                    return Err(BackendError::unsupported(
                        site,
                        "a payload with many fields",
                    ));
                }
            },
            _ => {
                return Err(BackendError::unsupported(
                    site,
                    "a payload that is no handle",
                ));
            }
        };
        let succeeded = self.context.append_basic_block(frame.function, "result.ok");
        let failed_block = self
            .context
            .append_basic_block(frame.function, "result.err");
        let done = self
            .context
            .append_basic_block(frame.function, "result.done");
        built(
            self.builder
                .build_conditional_branch(failed, failed_block, succeeded),
        )?;
        self.builder.position_at_end(succeeded);
        self.store_tag(result.ptr, 0)?;
        built(
            self.builder
                .build_store(self.offset(result.ptr, held)?, handle),
        )?;
        built(self.builder.build_unconditional_branch(done))?;
        self.builder.position_at_end(failed_block);
        self.store_tag(result.ptr, 1)?;
        self.build_error(
            self.offset(result.ptr, failure.offset)?,
            &failure.ty,
            kind,
            site,
        )?;
        built(self.builder.build_unconditional_branch(done))?;
        self.builder.position_at_end(done);
        Ok(())
    }

    fn build_error(
        &mut self,
        at: PointerValue<'ctx>,
        ty: &Type,
        kind: IntValue<'ctx>,
        site: Site<'_>,
    ) -> Result<(), BackendError> {
        let wrapper = self.layout(ty)?;
        let Repr::Record(members) = &wrapper.repr else {
            return Err(BackendError::unsupported(
                site,
                "an error that is not a record",
            ));
        };
        let [payload, location, retained] = members.as_slice() else {
            return Err(BackendError::unsupported(
                site,
                "an error with other fields",
            ));
        };
        built(self.builder.build_memset(
            at,
            1,
            self.context.i8_type().const_zero(),
            self.word.const_int(wrapper.size, false),
        ))?;
        let (Repr::Record(payload_members), Repr::Record(location_members)) = (
            self.layout(&payload.ty)?.repr,
            self.layout(&location.ty)?.repr,
        ) else {
            return Err(BackendError::unsupported(site, "an error with other parts"));
        };
        let (Some(code), Some(file)) = (payload_members.first(), location_members.first()) else {
            return Err(BackendError::unsupported(site, "an error with empty parts"));
        };
        built(
            self.builder
                .build_store(self.offset(at, payload.offset + code.offset)?, kind),
        )?;
        let empty = self.literal(&[]);
        built(
            self.builder
                .build_store(self.offset(at, location.offset + file.offset)?, empty),
        )?;
        let Repr::Enum { variants, .. } = self.layout(&retained.ty)?.repr else {
            return Err(BackendError::unsupported(
                site,
                "an error with another cause",
            ));
        };
        let none = variants.len().saturating_sub(1) as u64;
        self.store_tag(self.offset(at, retained.offset)?, none)
    }

    fn drop_place(
        &mut self,
        frame: &mut Frame<'ctx>,
        place: &Place<'_>,
        site: Site<'_>,
    ) -> Result<(), BackendError> {
        let slot = self.place(frame, place, site)?;
        if let Some(glue) = self.drop_glue(&slot.ty, site)? {
            built(self.builder.build_call(glue, &[slot.ptr.into()], ""))?;
        }
        Ok(())
    }

    fn drop_glue(
        &mut self,
        ty: &Type,
        site: Site<'_>,
    ) -> Result<Option<FunctionValue<'ctx>>, BackendError> {
        let name = if let Some(element) = self.facts.is_list(ty) {
            if !self.facts.is_string_or_bytes(element) {
                return Err(BackendError::unsupported(site, "a drop of this list"));
            }
            format!("rill.drop.list<{}>", self.facts.glue_name(element))
        } else if self.facts.is_string_or_bytes(ty) {
            format!("rill.drop.{}", self.facts.glue_name(ty))
        } else {
            return match self.layout(ty)?.repr {
                Repr::Unit | Repr::Int(_) | Repr::View | Repr::Pointer => Ok(None),
                Repr::Text => Err(BackendError::unsupported(site, "a drop of this value")),
                Repr::Record(members) => self.record_glue(ty, site, &members),
                Repr::Enum { tag_bits, variants } => self.enum_glue(ty, site, tag_bits, &variants),
            };
        };
        if let Some(function) = self.module.get_function(&name) {
            return Ok(Some(function));
        }
        let resume = self.builder.get_insert_block();
        let function = self.module.add_function(
            &name,
            self.context
                .void_type()
                .fn_type(&[self.pointer.into()], false),
            Some(Linkage::Internal),
        );
        let entry = self.context.append_basic_block(function, "entry");
        self.builder.position_at_end(entry);
        let at = function
            .get_nth_param(0)
            .map(|parameter| parameter.into_pointer_value())
            .ok_or_else(|| BackendError::internal("a drop glue lost its parameter"))?;
        if let Some(element) = self.facts.is_list(ty).cloned() {
            let glue = self
                .drop_glue(&element, site)?
                .ok_or_else(|| BackendError::internal("a list element with no drop glue"))?;
            let handle = self.load_pointer(at)?;
            self.call_runtime(
                "rill_rt_list_w24_dispose",
                self.context
                    .void_type()
                    .fn_type(&[self.pointer.into(), self.pointer.into()], false),
                &[
                    handle.into(),
                    glue.as_global_value().as_pointer_value().into(),
                ],
            )?;
            built(self.builder.build_return(None))?;
        } else {
            let pointer = self.load_pointer(self.field(at, 0)?)?;
            let capacity = self.load_word(self.field(at, 2)?)?;
            let release = self.context.append_basic_block(function, "release");
            let done = self.context.append_basic_block(function, "done");
            let owns = built(self.builder.build_int_compare(
                IntPredicate::NE,
                capacity,
                self.word.const_zero(),
                "owns",
            ))?;
            built(self.builder.build_conditional_branch(owns, release, done))?;
            self.builder.position_at_end(release);
            let one = self.word.const_int(1, false);
            self.call_runtime(
                "rill_rt_release",
                self.context.void_type().fn_type(
                    &[self.pointer.into(), self.word.into(), self.word.into()],
                    false,
                ),
                &[pointer.into(), capacity.into(), one.into()],
            )?;
            built(self.builder.build_unconditional_branch(done))?;
            self.builder.position_at_end(done);
            built(self.builder.build_return(None))?;
        }
        if let Some(resume) = resume {
            self.builder.position_at_end(resume);
        }
        Ok(Some(function))
    }

    fn owns_heap(&self, ty: &Type, site: Site<'_>) -> Result<bool, BackendError> {
        if self.facts.is_string_or_bytes(ty) {
            return Ok(true);
        }
        match self.layout(ty)?.repr {
            Repr::Record(members) => {
                for member in &members {
                    if self.owns_heap(&member.ty, site)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            Repr::Enum { variants, .. } => {
                for variant in &variants {
                    for member in &variant.payload {
                        if self.owns_heap(&member.ty, site)? {
                            return Ok(true);
                        }
                    }
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    fn record_glue(
        &mut self,
        ty: &Type,
        site: Site<'_>,
        members: &[Member],
    ) -> Result<Option<FunctionValue<'ctx>>, BackendError> {
        if !self.owns_heap(ty, site)? {
            return Ok(None);
        }
        let name = format!("rill.drop.{}", self.facts.glue_name(ty));
        if let Some(function) = self.module.get_function(&name) {
            return Ok(Some(function));
        }
        let resume = self.builder.get_insert_block();
        let function = self.module.add_function(
            &name,
            self.context
                .void_type()
                .fn_type(&[self.pointer.into()], false),
            Some(Linkage::Internal),
        );
        let entry = self.context.append_basic_block(function, "entry");
        self.builder.position_at_end(entry);
        let at = function
            .get_nth_param(0)
            .map(|parameter| parameter.into_pointer_value())
            .ok_or_else(|| BackendError::internal("a drop glue lost its parameter"))?;
        for member in members.iter().rev() {
            if self.owns_heap(&member.ty, site)? {
                let glue = self
                    .drop_glue(&member.ty, site)?
                    .ok_or_else(|| BackendError::internal("an owned member with no drop glue"))?;
                let address = self.offset(at, member.offset)?;
                built(self.builder.build_call(glue, &[address.into()], ""))?;
            }
        }
        built(self.builder.build_return(None))?;
        if let Some(resume) = resume {
            self.builder.position_at_end(resume);
        }
        Ok(Some(function))
    }

    fn enum_glue(
        &mut self,
        ty: &Type,
        site: Site<'_>,
        tag_bits: u32,
        variants: &[Variant],
    ) -> Result<Option<FunctionValue<'ctx>>, BackendError> {
        if !self.owns_heap(ty, site)? {
            return Ok(None);
        }
        let name = format!("rill.drop.{}", self.facts.glue_name(ty));
        if let Some(function) = self.module.get_function(&name) {
            return Ok(Some(function));
        }
        let resume = self.builder.get_insert_block();
        let function = self.module.add_function(
            &name,
            self.context
                .void_type()
                .fn_type(&[self.pointer.into()], false),
            Some(Linkage::Internal),
        );
        let entry = self.context.append_basic_block(function, "entry");
        self.builder.position_at_end(entry);
        let at = function
            .get_nth_param(0)
            .map(|parameter| parameter.into_pointer_value())
            .ok_or_else(|| BackendError::internal("a drop glue lost its parameter"))?;
        let tag = built(self.builder.build_load(self.int(tag_bits), at, "tag"))?.into_int_value();
        let done = self.context.append_basic_block(function, "done");
        let mut checks = Vec::with_capacity(variants.len());
        let mut cases = Vec::with_capacity(variants.len());
        for _ in variants {
            checks.push(self.context.append_basic_block(function, "check"));
            cases.push(self.context.append_basic_block(function, "case"));
        }
        built(self.builder.build_unconditional_branch(checks[0]))?;
        for (index, variant) in variants.iter().enumerate() {
            let rest = if index + 1 < variants.len() {
                checks[index + 1]
            } else {
                done
            };
            self.builder.position_at_end(checks[index]);
            let expected = tag.get_type().const_int(index as u64, false);
            let condition =
                built(
                    self.builder
                        .build_int_compare(IntPredicate::EQ, tag, expected, "variant"),
                )?;
            built(
                self.builder
                    .build_conditional_branch(condition, cases[index], rest),
            )?;
            self.builder.position_at_end(cases[index]);
            for member in variant.payload.iter().rev() {
                if self.owns_heap(&member.ty, site)? {
                    let glue = self.drop_glue(&member.ty, site)?.ok_or_else(|| {
                        BackendError::internal("an owned member with no drop glue")
                    })?;
                    let address = self.offset(at, member.offset)?;
                    built(self.builder.build_call(glue, &[address.into()], ""))?;
                }
            }
            built(self.builder.build_unconditional_branch(done))?;
        }
        self.builder.position_at_end(done);
        built(self.builder.build_return(None))?;
        if let Some(resume) = resume {
            self.builder.position_at_end(resume);
        }
        Ok(Some(function))
    }

    fn cell_type(&self) -> StructType<'ctx> {
        self.context.struct_type(
            &[self.pointer.into(), self.word.into(), self.word.into()],
            false,
        )
    }

    fn field(
        &self,
        cell: PointerValue<'ctx>,
        index: u32,
    ) -> Result<PointerValue<'ctx>, BackendError> {
        built(
            self.builder
                .build_struct_gep(self.cell_type(), cell, index, "field"),
        )
    }

    fn load_pointer(&self, at: PointerValue<'ctx>) -> Result<PointerValue<'ctx>, BackendError> {
        Ok(built(self.builder.build_load(self.pointer, at, "pointer"))?.into_pointer_value())
    }

    fn load_word(&self, at: PointerValue<'ctx>) -> Result<IntValue<'ctx>, BackendError> {
        Ok(built(self.builder.build_load(self.word, at, "word"))?.into_int_value())
    }

    fn load_view(
        &self,
        at: PointerValue<'ctx>,
    ) -> Result<(PointerValue<'ctx>, IntValue<'ctx>), BackendError> {
        Ok((
            self.load_pointer(self.field(at, 0)?)?,
            self.load_word(self.field(at, 1)?)?,
        ))
    }

    fn call_pointer(
        &self,
        name: &str,
        ty: FunctionType<'ctx>,
        arguments: &[BasicMetadataValueEnum<'ctx>],
    ) -> Result<PointerValue<'ctx>, BackendError> {
        let function = self.runtime(name, ty);
        match built(self.builder.build_call(function, arguments, name))?.try_as_basic_value() {
            ValueKind::Basic(value) => Ok(value.into_pointer_value()),
            ValueKind::Instruction(_) => {
                Err(BackendError::internal("a runtime call returned no pointer"))
            }
        }
    }

    fn append_text(
        &self,
        cell: PointerValue<'ctx>,
        text: PointerValue<'ctx>,
        text_length: IntValue<'ctx>,
    ) -> Result<(), BackendError> {
        let Some(function) = self.builder.get_insert_block().and_then(|b| b.get_parent()) else {
            return Err(BackendError::internal("an append outside a function"));
        };
        let pointer = self.load_pointer(self.field(cell, 0)?)?;
        let length = self.load_word(self.field(cell, 1)?)?;
        let capacity = self.load_word(self.field(cell, 2)?)?;
        let needed = built(self.builder.build_int_add(length, text_length, "needed"))?;
        let fits =
            built(
                self.builder
                    .build_int_compare(IntPredicate::ULE, needed, capacity, "fits"),
            )?;
        let current = self.context.append_basic_block(function, "append.current");
        let grow = self.context.append_basic_block(function, "append.grow");
        let copy = self.context.append_basic_block(function, "append.copy");
        built(self.builder.build_conditional_branch(fits, current, grow))?;
        self.builder.position_at_end(grow);
        let doubled = built(self.builder.build_int_add(capacity, capacity, "doubled"))?;
        let larger =
            built(
                self.builder
                    .build_int_compare(IntPredicate::UGT, doubled, needed, "larger"),
            )?;
        let grown =
            built(self.builder.build_select(larger, doubled, needed, "grown"))?.into_int_value();
        let one = self.word.const_int(1, false);
        let function_grow = self.runtime(
            "rill_rt_grow",
            self.pointer.fn_type(
                &[
                    self.pointer.into(),
                    self.word.into(),
                    self.word.into(),
                    self.word.into(),
                ],
                false,
            ),
        );
        let moved = match built(self.builder.build_call(
            function_grow,
            &[pointer.into(), capacity.into(), one.into(), grown.into()],
            "grown",
        ))?
        .try_as_basic_value()
        {
            ValueKind::Basic(value) => value.into_pointer_value(),
            ValueKind::Instruction(_) => {
                return Err(BackendError::internal("the allocator returned no pointer"));
            }
        };
        built(self.builder.build_unconditional_branch(copy))?;
        self.builder.position_at_end(current);
        built(self.builder.build_unconditional_branch(copy))?;
        self.builder.position_at_end(copy);
        let backing = built(self.builder.build_phi(self.pointer, "backing"))?;
        backing.add_incoming(&[(&pointer, current), (&moved, grow)]);
        let room = built(self.builder.build_phi(self.word, "room"))?;
        room.add_incoming(&[(&capacity, current), (&grown, grow)]);
        let backing = backing.as_basic_value().into_pointer_value();
        // SAFETY: `backing` holds at least `needed` bytes, so `length` bytes in is in bounds.
        let at = unsafe {
            built(
                self.builder
                    .build_gep(self.context.i8_type(), backing, &[length], "end"),
            )?
        };
        built(self.builder.build_memcpy(at, 1, text, 1, text_length))?;
        built(self.builder.build_store(self.field(cell, 0)?, backing))?;
        built(self.builder.build_store(self.field(cell, 1)?, needed))?;
        built(
            self.builder
                .build_store(self.field(cell, 2)?, room.as_basic_value().into_int_value()),
        )?;
        Ok(())
    }

    fn runtime(&self, name: &str, ty: inkwell::types::FunctionType<'ctx>) -> FunctionValue<'ctx> {
        self.module
            .get_function(name)
            .unwrap_or_else(|| self.module.add_function(name, ty, None))
    }

    fn call_runtime(
        &self,
        name: &str,
        ty: inkwell::types::FunctionType<'ctx>,
        arguments: &[BasicMetadataValueEnum<'ctx>],
    ) -> Result<(), BackendError> {
        let function = self.runtime(name, ty);
        built(self.builder.build_call(function, arguments, ""))?;
        Ok(())
    }

    fn literal(&mut self, bytes: &[u8]) -> PointerValue<'ctx> {
        if bytes.is_empty() {
            return self.word.const_int(1, false).const_to_pointer(self.pointer);
        }
        if let Some(global) = self.literals.get(bytes) {
            return global.as_pointer_value();
        }
        let array = self.context.const_string(bytes, false);
        let global = self.module.add_global(
            array.get_type(),
            None,
            &format!("rill.literal.{}", self.literals.len()),
        );
        global.set_initializer(&array);
        global.set_constant(true);
        global.set_linkage(Linkage::Private);
        global.set_unnamed_addr(true);
        global.set_alignment(1);
        self.literals.insert(bytes.to_vec(), global);
        global.as_pointer_value()
    }

    fn store_owned_literal(
        &mut self,
        at: PointerValue<'ctx>,
        bytes: &[u8],
    ) -> Result<(), BackendError> {
        let length = self.word.const_int(bytes.len() as u64, false);
        let (pointer, capacity) = if bytes.is_empty() {
            (self.literal(bytes), self.word.const_zero())
        } else {
            let source = self.literal(bytes);
            let one = self.word.const_int(1, false);
            let pointer = self.call_pointer(
                "rill_rt_allocate",
                self.pointer
                    .fn_type(&[self.word.into(), self.word.into()], false),
                &[length.into(), one.into()],
            )?;
            built(self.builder.build_memcpy(pointer, 1, source, 1, length))?;
            (pointer, length)
        };
        built(self.builder.build_store(self.field(at, 0)?, pointer))?;
        built(self.builder.build_store(self.field(at, 1)?, length))?;
        built(self.builder.build_store(self.field(at, 2)?, capacity))?;
        Ok(())
    }
}
