use crate::error::BackendError;
use crate::syntax;
use crate::types::{Layout, Member, Passing, Repr, Type, Variant};
use compiler::analysis::ownership::{Place, Projection, SlotIndex};
use compiler::analysis::scalars::{CallFacts, LiteralEvidence, LiteralValue, NodeFactKind, Site};
use compiler::analysis::typed::{PrimitiveOperation, TypedReport};
use compiler::analysis::{DeclarationFacts, DeclarationShape, Payload, Substitution, TypeTerm};
use compiler::lexer::TokenKind;
use compiler::loader::{DeclarationId, DeclarationKind, DeclarationOrdinal, Graph, Module};
use compiler::parser::NodeId;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub(crate) struct Parameter {
    pub node: NodeId,
    pub ty: Type,
    pub passing: Passing,
}

#[derive(Clone, Debug)]
pub(crate) struct Signature {
    pub parameters: Vec<Parameter>,
    pub result: Option<Type>,
    pub never: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bridge {
    CaptureInputs,
    DecodeArguments,
    ListLookup,
}

pub(crate) struct Facts<'a, 'g> {
    graph: &'a Graph,
    typed: &'a TypedReport<'g>,
    shapes: BTreeMap<DeclarationOrdinal, &'a DeclarationFacts<'g>>,
    list: Option<DeclarationOrdinal>,
    bytes: Option<DeclarationOrdinal>,
}

impl<'a, 'g> Facts<'a, 'g> {
    pub fn new(graph: &'a Graph, typed: &'a TypedReport<'g>) -> Self {
        let inventory = typed.inventory();
        let mut shapes = BTreeMap::new();
        for facts in inventory.type_facts().declarations() {
            shapes.insert(facts.declaration.id.ordinal, facts);
        }
        for declaration in graph
            .modules()
            .iter()
            .flat_map(|module| &module.declarations)
            .filter(|declaration| declaration.id.kind == DeclarationKind::Family)
        {
            if let Ok(Some(family)) = inventory.family(&declaration.id) {
                for implementation in &family.implementations {
                    shapes.insert(
                        implementation.header.declaration.id.ordinal,
                        &implementation.header,
                    );
                }
            }
        }
        Self {
            graph,
            typed,
            shapes,
            list: typed.list_role().map(|role| role.declaration.id.ordinal),
            bytes: typed.bytes_role().map(|role| role.id.ordinal),
        }
    }

    pub fn bridge(&self, id: &DeclarationId) -> Option<Bridge> {
        match self.typed.env_bridge(id) {
            Some(PrimitiveOperation::CaptureInputs) => return Some(Bridge::CaptureInputs),
            Some(PrimitiveOperation::DecodeArguments) => return Some(Bridge::DecodeArguments),
            _ => {}
        }
        self.typed
            .list_lookup_bridge()
            .filter(|bridge| bridge.id.ordinal == id.ordinal)
            .map(|_| Bridge::ListLookup)
    }

    pub fn is_bytes(&self, ty: &Type) -> bool {
        matches!(ty, Type::Nominal { declaration, .. } if Some(declaration.ordinal) == self.bytes)
    }

    pub fn place_type(
        &self,
        slots: &SlotIndex<'_, '_>,
        place: &Place<'_>,
        substitution: &[Type],
    ) -> Result<Type, BackendError> {
        let root = slots
            .get(place.root.node)
            .and_then(|term| Type::resolve(term, substitution))
            .ok_or_else(|| BackendError::internal("a place whose type the MIR does not record"))?;
        match place.projection {
            None => Ok(root),
            Some(Projection::Field(field)) => {
                let Some(Repr::Record(members)) = self.layout(&root).map(|layout| layout.repr)
                else {
                    return Err(BackendError::unsupported(
                        place.root,
                        "a field of a non-record",
                    ));
                };
                members
                    .into_iter()
                    .find(|member| member.declaration == Some(field.id.ordinal))
                    .map(|member| member.ty)
                    .ok_or_else(|| BackendError::internal("a field the record does not have"))
            }
            Some(_) => Err(BackendError::unsupported(place.root, "a projected place")),
        }
    }

    pub fn substitution(
        &self,
        call: &CallFacts<'_>,
        callee: &DeclarationId,
        caller: &[Type],
        arguments: &[Type],
        site: Site<'_>,
    ) -> Result<Vec<Type>, BackendError> {
        let named = call.callee == callee
            || call
                .selection
                .as_ref()
                .is_some_and(|selection| selection.implementation == callee);
        if named {
            return callee_substitution(call, callee, caller, site);
        }
        let facts = self
            .shapes
            .get(&callee.ordinal)
            .ok_or_else(|| BackendError::internal("a callee without a published signature"))?;
        let DeclarationShape::Function { parameters, .. } = &facts.shape else {
            return Err(BackendError::internal("a callee that is not a function"));
        };
        let mut found: Vec<Option<Type>> = vec![None; facts.binders.len()];
        for (parameter, actual) in parameters.iter().zip(arguments) {
            if !unify(&parameter.ty, actual, &mut found) {
                return Err(BackendError::unsupported(
                    site,
                    "a call whose arguments do not match the callee's parameters",
                ));
            }
        }
        found
            .into_iter()
            .map(|argument| {
                argument.ok_or_else(|| BackendError::internal("a type argument no parameter fixes"))
            })
            .collect()
    }

    pub fn is_string_or_bytes(&self, ty: &Type) -> bool {
        *ty == Type::Primitive("string") || self.is_bytes(ty)
    }

    pub fn glue_name(&self, ty: &Type) -> String {
        match ty {
            Type::Primitive("string") => "string".into(),
            _ if self.is_bytes(ty) => "bytes".into(),
            other => other.to_string(),
        }
    }

    pub fn is_list<'t>(&self, ty: &'t Type) -> Option<&'t Type> {
        match ty {
            Type::Nominal {
                declaration,
                arguments,
            } if Some(declaration.ordinal) == self.list => arguments.first(),
            _ => None,
        }
    }

    pub fn layout(&self, ty: &Type) -> Option<Layout> {
        let scalar = |bits: u32| {
            let size = u64::from(bits / 8);
            Some(Layout {
                repr: Repr::Int(bits),
                size,
                align: size,
            })
        };
        let word = |repr: Repr, size: u64| {
            Some(Layout {
                repr,
                size,
                align: 8,
            })
        };
        match ty {
            Type::Primitive("string") => word(Repr::Text, 24),
            Type::Primitive("void" | "never") => Some(Layout {
                repr: Repr::Unit,
                size: 0,
                align: 1,
            }),
            Type::Primitive("bool" | "i8" | "u8") => scalar(8),
            Type::Primitive("i16" | "u16") => scalar(16),
            Type::Primitive("char" | "i32" | "u32") => scalar(32),
            Type::Primitive("i64" | "u64") => scalar(64),
            Type::Primitive(_) | Type::Tuple(_) => None,
            Type::Reference {
                mutable: false,
                referent,
            } if self.is_string_or_bytes(referent) => word(Repr::View, 16),
            Type::Reference { .. } => word(Repr::Pointer, 8),
            Type::Nominal { declaration, .. } if Some(declaration.ordinal) == self.list => {
                word(Repr::Pointer, 8)
            }
            Type::Nominal { .. } if self.is_bytes(ty) => word(Repr::Text, 24),
            Type::Nominal {
                declaration,
                arguments,
            } => {
                let facts = self.shapes.get(&declaration.ordinal)?;
                match &facts.shape {
                    DeclarationShape::Record { fields } => {
                        let members = fields
                            .iter()
                            .map(|field| {
                                Some((
                                    Type::resolve(&field.ty, arguments)?,
                                    Some(field.declaration.id.ordinal),
                                ))
                            })
                            .collect::<Option<Vec<_>>>()?;
                        let (members, size, align) = self.lay_out_members(members, 0)?;
                        Some(Layout {
                            repr: Repr::Record(members),
                            size,
                            align,
                        })
                    }
                    DeclarationShape::Enum { variants } => {
                        let mut payloads = Vec::new();
                        for variant in variants {
                            let types = match &variant.payload {
                                Payload::Unit => Vec::new(),
                                Payload::Tuple(types) => types
                                    .iter()
                                    .map(|ty| Some((Type::resolve(ty, arguments)?, None)))
                                    .collect::<Option<Vec<_>>>()?,
                                Payload::Record(fields) => fields
                                    .iter()
                                    .map(|field| {
                                        Some((
                                            Type::resolve(&field.ty, arguments)?,
                                            Some(field.declaration.id.ordinal),
                                        ))
                                    })
                                    .collect::<Option<Vec<_>>>()?,
                            };
                            payloads.push((variant.declaration.id.ordinal, types));
                        }
                        let tag_bits = match payloads.len() {
                            0..=0xff => 8,
                            0x100..=0xffff => 16,
                            _ => 32,
                        };
                        let tag_size = u64::from(tag_bits / 8);
                        let mut payload_align = 1;
                        let mut laid = Vec::new();
                        for (declaration, types) in payloads {
                            let (members, size, align) = self.lay_out_members(types, 0)?;
                            payload_align = payload_align.max(align);
                            laid.push((declaration, members, size));
                        }
                        let payload_offset = tag_size.next_multiple_of(payload_align);
                        let align = payload_align.max(tag_size);
                        let mut largest = 0;
                        let variants = laid
                            .into_iter()
                            .map(|(declaration, members, size)| {
                                largest = u64::max(largest, size);
                                Variant {
                                    declaration,
                                    payload: members
                                        .into_iter()
                                        .map(|member| Member {
                                            offset: member.offset + payload_offset,
                                            ..member
                                        })
                                        .collect(),
                                }
                            })
                            .collect();
                        Some(Layout {
                            repr: Repr::Enum { tag_bits, variants },
                            size: (payload_offset + largest).next_multiple_of(align),
                            align,
                        })
                    }
                    DeclarationShape::Function { .. } => None,
                }
            }
        }
    }

    fn lay_out_members(
        &self,
        types: Vec<(Type, Option<DeclarationOrdinal>)>,
        start: u64,
    ) -> Option<(Vec<Member>, u64, u64)> {
        let mut offset = start;
        let mut align = 1;
        let mut members = Vec::new();
        for (ty, declaration) in types {
            let layout = self.layout(&ty)?;
            offset = offset.next_multiple_of(layout.align);
            align = align.max(layout.align);
            members.push(Member {
                offset,
                ty,
                declaration,
            });
            offset += layout.size;
        }
        Some((members, offset.next_multiple_of(align), align))
    }

    pub fn signature(
        &self,
        id: &DeclarationId,
        substitution: &[Type],
    ) -> Result<Signature, BackendError> {
        let (module, declaration) = syntax::declaration(self.graph, id)?;
        let unsupported =
            |what: String| BackendError::unsupported_at(&module.key.path, &declaration.span, what);
        let facts = self.shapes.get(&id.ordinal).ok_or_else(|| {
            BackendError::internal("a reached body without a published signature")
        })?;
        if facts.binders.len() != substitution.len() {
            return Err(unsupported(
                "a generic body reached without its type arguments".into(),
            ));
        }
        let DeclarationShape::Function { parameters, result } = &facts.shape else {
            return Err(BackendError::internal(
                "a reached body that is not a function",
            ));
        };
        let mut lowered = Vec::new();
        for parameter in parameters {
            let ty = Type::resolve(&parameter.ty, substitution)
                .ok_or_else(|| unsupported("a parameter whose type has no lowering yet".into()))?;
            let passing = self
                .layout(&ty)
                .and_then(|layout| layout.passing())
                .ok_or_else(|| unsupported(format!("a parameter of type {ty}")))?;
            lowered.push(Parameter {
                node: parameter.declaration.node,
                ty,
                passing,
            });
        }
        let (result, never) = match Type::resolve(result, substitution) {
            Some(Type::Primitive("void")) => (None, false),
            Some(Type::Primitive("never")) => (None, true),
            Some(other) if self.layout(&other).is_some() => (Some(other), false),
            Some(other) => return Err(unsupported(format!("a result of type {other}"))),
            None => {
                return Err(unsupported(
                    "a result whose type has no lowering yet".into(),
                ));
            }
        };
        Ok(Signature {
            parameters: lowered,
            result,
            never,
        })
    }

    pub fn integer(&self, module: &Module, node: NodeId) -> Result<Option<i128>, BackendError> {
        let node = syntax::unwrap_groups(module, node)?;
        let literal = match self.expression(module, node)? {
            Some(expression) => expression.literal,
            None => self.pattern_literal(module, node)?,
        };
        Ok(match literal {
            Some(LiteralEvidence {
                value:
                    LiteralValue::Integer {
                        magnitude,
                        negative,
                    },
                ..
            }) => i128::try_from(magnitude)
                .ok()
                .map(|magnitude| if negative { -magnitude } else { magnitude }),
            _ => None,
        })
    }

    fn pattern_literal(
        &self,
        module: &Module,
        node: NodeId,
    ) -> Result<Option<LiteralEvidence<'g>>, BackendError> {
        let facts = self
            .typed
            .bodies()
            .node(module, node)
            .map_err(|_| BackendError::internal("a node the typed report does not cover"))?;
        Ok(facts.and_then(|facts| match &facts.kind {
            NodeFactKind::PatternLiteral { evidence, .. } => Some(*evidence),
            _ => None,
        }))
    }

    pub fn boolean(&self, module: &Module, node: NodeId) -> Result<Option<bool>, BackendError> {
        let node = syntax::unwrap_groups(module, node)?;
        let Some(expression) = self.expression(module, node)? else {
            return Ok(None);
        };
        Ok(match expression.literal {
            Some(LiteralEvidence {
                value: LiteralValue::Boolean(value),
                ..
            }) => Some(value),
            _ => None,
        })
    }

    pub fn literal(&self, module: &Module, node: NodeId) -> Result<Option<Vec<u8>>, BackendError> {
        let node = syntax::unwrap_groups(module, node)?;
        let Some(expression) = self.expression(module, node)? else {
            return Ok(None);
        };
        let Some(LiteralEvidence {
            token: Some(token),
            value: LiteralValue::Decoded,
            ..
        }) = expression.literal
        else {
            return Ok(None);
        };
        let TokenKind::Literal(literal) = &token.kind else {
            return Ok(None);
        };
        if Type::resolve(&expression.ty, &[]).as_ref() != Some(&Type::Primitive("string")) {
            return Ok(None);
        }
        let text: String = literal.decoded.iter().map(|scalar| scalar.value).collect();
        Ok(Some(text.into_bytes()))
    }

    pub fn call(&self, module: &Module, node: NodeId) -> Result<&'a CallFacts<'g>, BackendError> {
        self.expression(module, node)?
            .and_then(|expression| expression.call.as_deref())
            .ok_or_else(|| BackendError::internal("a call the typed report has no call facts for"))
    }

    fn expression(
        &self,
        module: &Module,
        node: NodeId,
    ) -> Result<Option<&'a compiler::analysis::scalars::ExpressionFacts<'g>>, BackendError> {
        let facts = self
            .typed
            .bodies()
            .node(module, node)
            .map_err(|_| BackendError::internal("a node the typed report does not cover"))?;
        Ok(facts.and_then(|facts| match &facts.kind {
            NodeFactKind::Expression(expression) => Some(expression),
            _ => None,
        }))
    }
}

fn unify(term: &TypeTerm<'_>, actual: &Type, found: &mut [Option<Type>]) -> bool {
    match (term, actual) {
        (TypeTerm::Parameter { position, .. }, _) => match found.get_mut(*position) {
            Some(Some(known)) => known == actual,
            Some(slot) => {
                *slot = Some(actual.clone());
                true
            }
            None => false,
        },
        (TypeTerm::Primitive(intrinsic), Type::Primitive(name)) => intrinsic.name() == *name,
        (
            TypeTerm::Reference { mutable, referent },
            Type::Reference {
                mutable: actual_mutable,
                referent: actual,
            },
        ) => mutable == actual_mutable && unify(referent, actual, found),
        (
            TypeTerm::Nominal {
                declaration,
                arguments,
            },
            Type::Nominal {
                declaration: actual_declaration,
                arguments: actuals,
            },
        ) => {
            declaration.ordinal == actual_declaration.ordinal
                && arguments.len() == actuals.len()
                && arguments
                    .iter()
                    .zip(actuals)
                    .all(|(argument, actual)| unify(argument, actual, found))
        }
        _ => false,
    }
}

pub(crate) fn callee_substitution(
    call: &CallFacts<'_>,
    callee: &DeclarationId,
    caller: &[Type],
    site: Site<'_>,
) -> Result<Vec<Type>, BackendError> {
    let published = if call.callee == callee {
        &call.substitution
    } else {
        match &call.selection {
            Some(selection) if selection.implementation == callee => &selection.substitution,
            _ => {
                return Err(BackendError::internal(
                    "a call whose typed facts name another callee than its operation",
                ));
            }
        }
    };
    resolve_substitution(published, caller, site)
}

fn resolve_substitution(
    published: &[Substitution<'_>],
    caller: &[Type],
    site: Site<'_>,
) -> Result<Vec<Type>, BackendError> {
    let mut resolved: Vec<Option<Type>> = vec![None; published.len()];
    for entry in published {
        let ty = Type::resolve(&entry.argument, caller).ok_or_else(|| {
            BackendError::unsupported(site, "a type argument with no lowering yet")
        })?;
        let slot = resolved
            .get_mut(entry.position)
            .ok_or_else(|| BackendError::internal("a type argument position out of range"))?;
        *slot = Some(ty);
    }
    resolved
        .into_iter()
        .map(|ty| ty.ok_or_else(|| BackendError::internal("a missing type argument")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::analysis::AnalysisLimits;
    use compiler::analysis::typed::analyze_typed;
    use compiler::loader::{Limits, Prelude, Request, Selector, load};
    use compiler::parser::NodeKind;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(source: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "rill-codegen-facts-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(root.join("std")).unwrap();
            fs::create_dir_all(root.join("app")).unwrap();
            fs::write(
                root.join("std/core.rill"),
                "export function copy<T>(value: &T): T; export function dispose<T>(value: T): void;",
            )
            .unwrap();
            fs::write(root.join("app/main.rill"), source).unwrap();
            Self(root)
        }

        fn graph(&self) -> Graph {
            let selector = |name: &str| Selector {
                module: "core.rill".into(),
                name: name.into(),
            };
            load(Request {
                entry: self.0.join("app/main.rill"),
                standard_root: self.0.join("std"),
                prelude: Prelude {
                    copy: selector("copy"),
                    dispose: selector("dispose"),
                },
                target: "facts-test".into(),
                options: Default::default(),
                test_mode: false,
                limits: Limits::default(),
            })
            .unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn string() -> Type {
        Type::Primitive("string")
    }

    fn view() -> Type {
        Type::Reference {
            mutable: false,
            referent: Box::new(string()),
        }
    }

    fn main(graph: &Graph) -> &Module {
        graph
            .modules()
            .iter()
            .find(|module| module.key.path == "main.rill")
            .unwrap()
    }

    fn function<'g>(module: &'g Module, name: &str) -> &'g DeclarationId {
        &module
            .declarations
            .iter()
            .find(|declaration| {
                declaration.name.as_deref() == Some(name)
                    && declaration.id.kind == DeclarationKind::Function
            })
            .unwrap()
            .id
    }

    fn substitution_at_call_of(
        graph: &Graph,
        facts: &Facts<'_, '_>,
        name: &str,
        caller: &[Type],
    ) -> Result<Vec<Type>, String> {
        let module = main(graph);
        let callee = function(module, name);
        let (node, call) = (0..module.syntax.nodes.len())
            .filter(|&node| module.syntax.nodes[node].kind == NodeKind::Call)
            .find_map(|node| {
                let call = facts.call(module, node).ok()?;
                (call.callee == callee).then_some((node, call))
            })
            .expect("a call of the function");
        let site = Site {
            module: &module.key,
            node,
            span: &module.syntax.nodes[node].span,
        };
        callee_substitution(call, callee, caller, site).map_err(|error| error.to_string())
    }

    #[test]
    fn a_generic_signature_is_resolved_through_the_instances_type_arguments() {
        let fixture = Fixture::new("function keep<T>(value: T): void { }\nkeep(\"a\");\n");
        let graph = fixture.graph();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .finished()
            .expect("the default limits finish");
        let facts = Facts::new(&graph, &typed);
        let keep = function(main(&graph), "keep");
        let shapes = |argument: Type| {
            facts
                .signature(keep, &[argument])
                .map(|signature| {
                    signature
                        .parameters
                        .iter()
                        .map(|parameter| parameter.passing)
                        .collect::<Vec<_>>()
                })
                .map_err(|error| error.to_string())
        };
        assert_eq!(shapes(string()), Ok(vec![Passing::Text]));
        assert_eq!(shapes(view()), Ok(vec![Passing::View]));
        assert_eq!(
            shapes(Type::Primitive("u64")),
            Ok(vec![Passing::Scalar(64)])
        );
        let refused = shapes(Type::Primitive("f32")).unwrap_err();
        assert!(refused.contains("a parameter of type f32"), "{refused}");
        let missing = facts.signature(keep, &[]).unwrap_err().to_string();
        assert!(missing.contains("without its type arguments"), "{missing}");
    }

    #[test]
    fn a_call_publishes_the_type_arguments_of_its_instance() {
        let fixture = Fixture::new("function keep<T>(value: T): void { }\nkeep(\"a\");\n");
        let graph = fixture.graph();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .finished()
            .expect("the default limits finish");
        let facts = Facts::new(&graph, &typed);
        assert_eq!(
            substitution_at_call_of(&graph, &facts, "keep", &[]),
            Ok(vec![string()])
        );
    }

    #[test]
    fn a_call_inside_a_generic_body_resolves_its_arguments_through_the_callers_instance() {
        let fixture = Fixture::new(
            "function inner<U>(value: U): void { }\nfunction outer<T>(value: T): void { inner(value); }\nouter(\"a\");\n",
        );
        let graph = fixture.graph();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .finished()
            .expect("the default limits finish");
        let facts = Facts::new(&graph, &typed);
        assert_eq!(
            substitution_at_call_of(&graph, &facts, "inner", &[view()]),
            Ok(vec![view()])
        );
        assert_eq!(
            substitution_at_call_of(&graph, &facts, "inner", &[]).unwrap_err(),
            "backend failure: the backend cannot lower a type argument with no lowering yet at main.rill:2:37, which the compilable-program rule admitted"
        );
        assert_eq!(
            substitution_at_call_of(&graph, &facts, "outer", &[]),
            Ok(vec![string()])
        );
    }

    #[test]
    fn a_callee_the_facts_do_not_name_is_an_error() {
        let fixture = Fixture::new(
            "function a<T>(value: T): void { }\nfunction b<T>(value: T): void { }\na(\"a\");\n",
        );
        let graph = fixture.graph();
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .finished()
            .expect("the default limits finish");
        let facts = Facts::new(&graph, &typed);
        let module = main(&graph);
        let call = (0..module.syntax.nodes.len())
            .find_map(|node| facts.call(module, node).ok())
            .expect("a call");
        let site = Site {
            module: &module.key,
            node: 0,
            span: &module.syntax.nodes[0].span,
        };
        let error = callee_substitution(call, function(module, "b"), &[], site).unwrap_err();
        assert!(error.to_string().contains("another callee"), "{error}");
    }
}
