use super::*;
use crate::loader::{self, DeclarationKind};
use crate::parser::NodeKind;
use std::collections::BTreeMap;

/// Print one root's MIR as readable, stable text: the verdict and blocker,
/// blocks, slot types, disposer bodies, cancellation, replacement, delivery
/// judgments, fresh result storage and dependencies, with no source position,
/// node number, pointer or path. The text depends only on the analyzed
/// program, so a comment-only source edit leaves it unchanged and two
/// installs at different paths produce the same text. It charges no budget.
pub fn print_root(
    graph: &loader::Graph,
    report: &GraphReport<'_>,
    root: &RootReport<'_>,
) -> String {
    let mut printer = Printer::new(graph, report);
    printer.root(root);
    printer.finish()
}

const TOKEN: char = '\u{1}';
const CUT: usize = 120;

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone)]
struct Identity(u8, String, usize);

struct PlaceText {
    identity: Identity,
    sort: (usize, usize),
    text: String,
}

#[derive(Clone, Default)]
struct Section {
    own: Option<String>,
    section: String,
}

fn ref_in(labels: &[Section], block: usize) -> String {
    labels
        .get(block)
        .map(|section| section.section.clone())
        .unwrap_or_else(|| panic!("block {block} is in the MIR being printed"))
}

struct Printer<'g, 'a> {
    graph: &'a loader::Graph,
    report: &'a GraphReport<'g>,
    lines: Vec<String>,
    places: Vec<PlaceText>,
    labels: Vec<Section>,
}

impl<'g, 'a> Printer<'g, 'a> {
    fn new(graph: &'a loader::Graph, report: &'a GraphReport<'g>) -> Self {
        Self {
            graph,
            report,
            lines: Vec::new(),
            places: Vec::new(),
            labels: Vec::new(),
        }
    }

    fn push(&mut self, indent: usize, line: String) {
        self.lines.push(format!("{}{line}", " ".repeat(indent)));
    }

    fn module(&self, key: &ModuleKey) -> &'a loader::Module {
        self.graph
            .modules()
            .iter()
            .find(|m| &m.key == key)
            .unwrap_or_else(|| panic!("the module {} is in the graph", key.path))
    }

    fn root(&mut self, root: &RootReport<'g>) {
        let disposer = self
            .report
            .active_disposers()
            .iter()
            .any(|other| std::ptr::eq(other, root));
        let name = self.root_name(root.site().module, root.owner(), disposer);
        let completion = root.completion();
        let mut heading = format!("{name} {}", self.completion_word(completion));
        if completion == Completion::Incomplete
            && let Some(site) = root.blocked_at()
        {
            heading.push_str(&format!(", blocked at {}", self.site(site)));
        }
        self.push(0, heading);
        if let Some(mir) = root.ordinary_mir() {
            self.mir(mir, 0);
            self.labels = Self::labels_of(mir);
        }
        self.enabled_frame(root.enabled_frame());
        self.selected_call(root.selected_call());
        self.forwarded_call(root.forwarded_call());
        self.replacement_delivery(root.replacement_cancellation());
        for dependency in root.dependencies() {
            self.dependency(dependency);
        }
    }

    fn completion_word(&self, completion: Completion) -> &'static str {
        match completion {
            Completion::Checked => "Checked",
            Completion::SourceRejected => "SourceRejected",
            Completion::Incomplete => "Incomplete",
        }
    }

    fn root_name(&self, module: &ModuleKey, owner: BodyOwner<'g>, disposer: bool) -> String {
        let name = match owner {
            BodyOwner::Startup => format!("{}#Startup", module.path),
            BodyOwner::Declaration(id) => {
                format!("{}#{}", module.path, self.declaration_name(&id.module, id))
            }
        };
        if disposer {
            format!("disposer {name}")
        } else {
            name
        }
    }

    fn declaration_name(&self, key: &ModuleKey, id: &DeclarationId) -> String {
        let module = self.module(key);
        let declaration = module.declarations.iter().find(|d| &d.id == id);
        if !matches!(
            id.kind,
            DeclarationKind::Implementation | DeclarationKind::Expectation
        ) {
            return match declaration {
                Some(declaration) => match &declaration.name {
                    Some(name) => format!("{:?}:{}", declaration.id.kind, name),
                    None => format!("{:?}", declaration.id.kind),
                },
                None => format!("{:?}", id.kind),
            };
        }
        let text = declaration
            .map(|declaration| self.collapsed(declaration.span.bytes()))
            .unwrap_or_default();
        let base = format!("{:?}", id.kind);
        let equals: Vec<usize> = module
            .declarations
            .iter()
            .enumerate()
            .filter(|(_, other)| {
                other.id.kind == id.kind && self.collapsed(other.span.bytes()) == text
            })
            .map(|(index, _)| index)
            .collect();
        if equals.len() < 2 {
            return format!("{base}:{text}");
        }
        let ordinal = equals
            .iter()
            .position(|&index| &module.declarations[index].id == id)
            .expect("the declaration is among its equals");
        format!("{base}:{text}#{}", ordinal + 1)
    }

    fn site(&self, site: Site<'g>) -> String {
        format!("{} {}", site.module.path, self.collapsed(site.span.bytes()))
    }

    fn collapsed(&self, bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes);
        let mut out = String::new();
        let mut space = false;
        for ch in text.chars() {
            if ch.is_whitespace() {
                space = !out.is_empty();
            } else {
                if space {
                    out.push(' ');
                }
                space = false;
                match ch {
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                        out.push_str(&format!("\\x{:02x}", c as u32))
                    }
                    c => out.push(c),
                }
            }
        }
        if out.chars().count() > CUT {
            let head: String = out.chars().take(CUT).collect();
            format!("{head}...")
        } else {
            out
        }
    }

    fn temp_text(&self, key: &ModuleKey, span: &Span) -> String {
        let module = self.module(key);
        let mut text = String::new();
        for token in &module.syntax.lexed.tokens {
            if token.span.start() >= span.start() && token.span.end() <= span.end() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&self.collapsed(token.span.bytes()));
            }
        }
        text
    }

    fn place(&mut self, place: &Place<'g>) -> String {
        self.place_node(place.root.module, place.root.node, place.projection)
    }

    fn place_node(
        &mut self,
        key: &ModuleKey,
        node: usize,
        projection: Option<Projection<'g>>,
    ) -> String {
        let module = self.module(key);
        let named = matches!(
            module.syntax.nodes[node].kind,
            NodeKind::Name | NodeKind::NamePattern | NodeKind::Wildcard
        );
        let binder = matches!(
            module.syntax.nodes[node].kind,
            NodeKind::Parameter
                | NodeKind::ArrowParameter
                | NodeKind::Binding { .. }
                | NodeKind::GuardBinding
        );
        let mut text = if named {
            self.collapsed(module.syntax.nodes[node].span.bytes())
        } else if binder {
            match module.syntax.nodes[node].children.iter().find(|&&child| {
                matches!(
                    module.syntax.nodes[child].kind,
                    NodeKind::Name | NodeKind::NamePattern | NodeKind::Wildcard
                )
            }) {
                Some(&child) => self.collapsed(module.syntax.nodes[child].span.bytes()),
                None => {
                    let text = self.temp_text(key, &module.syntax.nodes[node].span);
                    format!("<{text}>")
                }
            }
        } else {
            let text = self.temp_text(key, &module.syntax.nodes[node].span);
            format!("<{text}>")
        };
        if let Some(projection) = projection {
            text.push_str(&self.projection(projection));
        }
        let identity = Identity(
            match module.key.origin {
                Origin::Application => 0,
                Origin::Standard => 1,
            },
            module.key.path.clone(),
            node,
        );
        let sort = (module.syntax.nodes[node].span.start(), node);
        let index = self.places.len();
        self.places.push(PlaceText {
            identity,
            sort,
            text: text.clone(),
        });
        format!("{TOKEN}{index}{TOKEN}")
    }

    fn projection(&self, projection: Projection<'g>) -> String {
        match projection {
            Projection::Field(field) => format!(".{}", field.name.as_deref().unwrap_or("?")),
            Projection::NestedField { outer, inner } => format!(
                ".{}.{}",
                outer.name.as_deref().unwrap_or("?"),
                inner.name.as_deref().unwrap_or("?")
            ),
            Projection::TupleElement(element) => format!(".{element}"),
            Projection::NestedTupleElement { outer, inner } => format!(".{outer}.{inner}"),
            Projection::VariantPayload { variant, index } => format!(
                ".{}[{}]",
                self.declaration_name(&variant.module, variant),
                index
            ),
        }
    }

    fn type_text(&self, ty: &Type<'g>) -> String {
        match ty.as_ref() {
            TypeTerm::Primitive(intrinsic) => intrinsic.name().to_string(),
            TypeTerm::Parameter {
                declaration,
                position,
            } => format!(
                "{}[{}",
                self.declaration_name(&declaration.module, declaration),
                position
            ),
            TypeTerm::Reference { mutable, referent } => format!(
                "&{}{}",
                if *mutable { "mut " } else { "" },
                self.type_text(referent)
            ),
            TypeTerm::Nominal {
                declaration,
                arguments,
            } => {
                if arguments.is_empty() {
                    self.declaration_name(&declaration.module, declaration)
                } else {
                    let arguments: Vec<String> =
                        arguments.iter().map(|ty| self.type_text(ty)).collect();
                    format!(
                        "{}<{}>",
                        self.declaration_name(&declaration.module, declaration),
                        arguments.join(", ")
                    )
                }
            }
            TypeTerm::Variant {
                parent,
                declaration,
            } => format!(
                "{}.{}",
                self.type_text(parent),
                self.declaration_name(&declaration.module, declaration)
            ),
            TypeTerm::Tuple(items) => {
                let items: Vec<String> = items.iter().map(|ty| self.type_text(ty)).collect();
                format!("({})", items.join(", "))
            }
            TypeTerm::Callable {
                mode,
                parameters,
                result,
            } => {
                let parameters: Vec<String> =
                    parameters.iter().map(|ty| self.type_text(ty)).collect();
                format!(
                    "{mode:?}({}) -> {}",
                    parameters.join(", "),
                    self.type_text(result)
                )
            }
        }
    }

    fn block_ref(&self, block: usize) -> String {
        self.labels
            .get(block)
            .map(|section| section.section.clone())
            .unwrap_or_else(|| panic!("block {block} is in the MIR being printed"))
    }

    fn labels_of(mir: &Mir<'g>) -> Vec<Section> {
        let count = mir.blocks.len();
        let mut predecessors: Vec<Vec<(usize, bool)>> = vec![Vec::new(); count];
        for (index, block) in mir.blocks.iter().enumerate() {
            match &block.terminator {
                Terminator::Goto(target) => predecessors[*target].push((index, true)),
                Terminator::Branch { yes, no } => {
                    predecessors[*yes].push((index, false));
                    predecessors[*no].push((index, false));
                }
                Terminator::BranchOn { test: _, yes, no } => {
                    predecessors[*yes].push((index, false));
                    predecessors[*no].push((index, false));
                }
                Terminator::Return | Terminator::FinishStartup | Terminator::FinishExpectation => {}
            }
        }
        let mut out: Vec<Section> = Vec::with_capacity(count);
        let mut next = 1usize;
        let mut section = String::new();
        let mut previous: Option<usize> = None;
        for (index, preds) in predecessors.iter().enumerate() {
            let joined = index != mir.entry
                && preds.len() == 1
                && preds[0].1
                && preds[0].0 == previous.unwrap_or(usize::MAX);
            if joined {
                out.push(Section {
                    own: None,
                    section: section.clone(),
                });
            } else {
                let label = format!("L{next}");
                next += 1;
                section = label.clone();
                out.push(Section {
                    own: Some(label),
                    section: section.clone(),
                });
            }
            previous = Some(index);
        }
        out
    }

    fn mir(&mut self, mir: &Mir<'g>, indent: usize) {
        let saved = std::mem::replace(&mut self.labels, Self::labels_of(mir));
        let cancellation = mir.cancellation();
        for (index, block) in mir.blocks.iter().enumerate() {
            if let Some(label) = &self.labels[index].own {
                self.push(indent, label.clone());
            }
            self.operation(&block.operation, indent + 2);
            self.terminator(&block.terminator, indent + 2);
            if block.fresh_result_storage.is_some() {
                self.push(indent + 2, "fresh result storage".to_string());
            }
            if let Some(successor) = cancellation.and_then(|proof| proof.successor(index)) {
                self.push(indent + 2, "delivery at this block:".to_string());
                self.cancellation_successor(successor, indent + 4);
            }
        }
        if let Some(first) = mir.blocks.first() {
            for (node, ty) in mir.slot_types() {
                let text = self.place_node(first.site.module, node, None);
                let __line_1 = format!("slot {text} : {}", self.type_text(ty));
                self.push(indent, __line_1);
            }
        }
        for (id, body) in mir.disposer_bodies.iter() {
            let __line_2 = format!("disposer body {}", self.decl(id));
            self.push(indent, __line_2);
            self.mir(body, indent + 2);
        }
        if let Some(cancellation) = mir.cancellation() {
            self.cancellation_proof(cancellation, indent);
        }
        if let Some(replacement) = mir.replacement_cancellation() {
            self.replacement_interval(replacement, indent);
        }
        if let Some(leaf) = mir.active_leaf {
            let __line_3 = format!("active leaf {}", self.decl(leaf));
            self.push(indent, __line_3);
        }
        self.labels = saved;
    }

    fn decl(&self, id: &DeclarationId) -> String {
        self.declaration_name(&id.module, id)
    }

    fn cancellation_proof(&mut self, proof: &Cancellation<'g>, indent: usize) {
        let __line_4 = format!("cancellation entry at {}", self.site(proof.entry_site));
        self.push(indent, __line_4);
        self.cancellation_exit("entry delivery", &proof.on_entry_delivery, indent);
        for (block, successor) in &proof.successors {
            let __line_5 = format!("{} delivers:", self.block_ref(*block));
            self.push(indent, __line_5);
            self.cancellation_successor(successor, indent + 2);
        }
    }

    fn cancellation_exit(&mut self, label: &str, exit: &CancellationExit<'g>, indent: usize) {
        match &exit.retained {
            None => {
                let line = format!("{label} retains nothing");
                self.push(indent, line);
            }
            Some(retained) => {
                let last_store = retained
                    .last_store
                    .map(|site| self.site(site))
                    .unwrap_or_else(|| "none".to_string());
                let __line_7 = format!(
                    "{label} retains {} last store {last_store}",
                    self.place(&retained.parameter)
                );
                self.push(indent, __line_7);
            }
        }
        if exit.cleanup.is_empty() {
            let __line_8 = format!("{label} cleans nothing");
            self.push(indent, __line_8);
        } else {
            self.cleanups(&exit.cleanup, indent);
        }
    }

    fn cleanups(&mut self, cleanups: &[Cleanup<'g>], indent: usize) {
        for cleanup in cleanups {
            self.cleanup(cleanup, indent);
        }
    }

    fn cleanup(&mut self, cleanup: &Cleanup<'g>, indent: usize) {
        let line = match cleanup {
            Cleanup::EndStorage(place) => format!("EndStorage {}", self.place(place)),
            Cleanup::Drop(place) => format!("Drop {}", self.place(place)),
            Cleanup::DropFreshResultError {
                operand,
                origin,
                variant,
                wrapper,
                storage_source: _,
            } => format!(
                "DropFreshResultError operand={} origin={} variant={} wrapper={}",
                self.place(operand),
                self.site(*origin),
                self.decl(variant),
                self.decl(wrapper)
            ),
            Cleanup::DropOptionPayload { operand, some } => format!(
                "DropOptionPayload operand={} some={}",
                self.place(operand),
                self.decl(some)
            ),
            Cleanup::DropCapture { closure, field } => format!(
                "DropCapture closure={} field={}",
                self.site(*closure),
                self.site(*field)
            ),
            Cleanup::ConsumeCallableTransfer { operand, layout } => format!(
                "ConsumeCallableTransfer operand={} layout={}",
                self.place(operand),
                self.callable_layout(layout)
            ),
            Cleanup::InvokeDisposer {
                operand,
                implementation,
            } => format!(
                "InvokeDisposer operand={} implementation={}",
                self.place(operand),
                self.decl(implementation)
            ),
            Cleanup::ReleaseGuard {
                operand,
                implementation,
                entry,
            } => format!(
                "ReleaseGuard operand={} implementation={} entry={}",
                self.place(operand),
                self.decl(implementation),
                self.decl(entry)
            ),
            Cleanup::DisposeListI32 {
                operand,
                implementation,
                bridge,
            } => format!(
                "DisposeListI32 operand={} implementation={} bridge={}",
                self.place(operand),
                self.decl(implementation),
                self.decl(bridge)
            ),
            Cleanup::DisposeList {
                operand,
                implementation,
                bridge,
                element,
            } => format!(
                "DisposeList operand={} implementation={} bridge={} element={}",
                self.place(operand),
                self.decl(implementation),
                self.decl(bridge),
                self.element_disposal(element)
            ),
            Cleanup::DisposeOwnedListIterI32 {
                cursor,
                implementation,
                bridge,
            } => format!(
                "DisposeOwnedListIterI32 cursor={} implementation={} bridge={}",
                self.place(cursor),
                self.decl(implementation),
                self.decl(bridge)
            ),
            Cleanup::DisposeListText {
                operand,
                implementation,
                bridge,
                element,
            } => format!(
                "DisposeListText operand={} implementation={} bridge={} element={}",
                self.place(operand),
                self.decl(implementation),
                self.decl(bridge),
                self.text_element_disposal(element)
            ),
            Cleanup::DisposeOwnedListIterText {
                cursor,
                implementation,
                bridge,
                element,
            } => format!(
                "DisposeOwnedListIterText cursor={} implementation={} bridge={} element={}",
                self.place(cursor),
                self.decl(implementation),
                self.decl(bridge),
                self.text_element_disposal(element)
            ),
            Cleanup::DropYieldedOptionText { operand, element } => format!(
                "DropYieldedOptionText operand={} element={}",
                self.place(operand),
                self.option_text_disposal(element)
            ),
            Cleanup::DisposeListOptionText {
                operand,
                implementation,
                bridge,
                element,
            } => format!(
                "DisposeListOptionText operand={} implementation={} bridge={} element={}",
                self.place(operand),
                self.decl(implementation),
                self.decl(bridge),
                self.option_text_disposal(element)
            ),
            Cleanup::DisposeOwnedListIterOptionText {
                cursor,
                implementation,
                bridge,
                element,
            } => format!(
                "DisposeOwnedListIterOptionText cursor={} implementation={} bridge={} element={}",
                self.place(cursor),
                self.decl(implementation),
                self.decl(bridge),
                self.option_text_disposal(element)
            ),
            Cleanup::DisposeOwnedListIterRecordText {
                cursor,
                implementation,
                bridge,
                element,
            } => format!(
                "DisposeOwnedListIterRecordText cursor={} implementation={} bridge={} element={}",
                self.place(cursor),
                self.decl(implementation),
                self.decl(bridge),
                self.record_text_disposal(element)
            ),
            Cleanup::DeferDisposerFields { from, into } => format!(
                "DeferDisposerFields from={} into={}",
                self.place(from),
                self.place(into)
            ),
        };
        self.push(indent, line);
    }

    fn element_disposal(&self, element: &ElementDisposal<'g>) -> String {
        match element {
            ElementDisposal::Owner(owner) => format!("Owner({})", self.decl(owner)),
        }
    }

    fn text_element_disposal(&self, element: &TextElementDisposal<'g>) -> String {
        format!(
            "{{ implementation={} bridge={} }}",
            self.decl(element.implementation),
            self.decl(element.bridge)
        )
    }

    fn option_text_disposal(&self, element: &OptionTextDisposal<'g>) -> String {
        format!(
            "{{ some={} none={} payload={} }}",
            self.decl(element.some),
            self.decl(element.none),
            self.text_element_disposal(&element.payload)
        )
    }

    fn record_text_disposal(&self, element: &RecordTextDisposal<'g>) -> String {
        format!(
            "{{ record={} field={} }}",
            self.decl(element.record),
            self.text_element_disposal(&element.field)
        )
    }

    fn callable_layout(&self, layout: &CallableLayout) -> String {
        let fields: Vec<String> = layout
            .0
            .iter()
            .map(|field| match field {
                CallableField::OwnedPrimitive(name) => format!("OwnedPrimitive({name})"),
                CallableField::SharedPrimitive(name) => format!("SharedPrimitive({name})"),
                CallableField::ExclusiveBool => "ExclusiveBool".to_string(),
                CallableField::OwnedString => "OwnedString".to_string(),
            })
            .collect();
        format!("[{}]", fields.join(", "))
    }

    fn capture_copy_effect(&self, effect: &CaptureCopyEffect<'g>) -> String {
        match effect {
            CaptureCopyEffect::Scalar {
                field,
                implementation,
                primitive,
            } => format!(
                "Scalar {{ field={} implementation={} primitive={primitive:?} }}",
                self.site(*field),
                self.decl(implementation)
            ),
            CaptureCopyEffect::Text {
                field,
                copy,
                dispose,
            } => format!(
                "Text {{ field={} copy={copy:?} dispose={dispose:?} }}",
                self.site(*field)
            ),
        }
    }

    fn cancellation_successor(&mut self, successor: &CancellationSuccessor<'g>, indent: usize) {
        match successor {
            CancellationSuccessor::LoopBackedge { on_delivery } => {
                self.push(indent, "loop backedge".to_string());
                self.cancellation_exit("delivery", on_delivery, indent);
            }
            CancellationSuccessor::CalleeEntry {
                callee,
                entry,
                on_delivery,
            } => {
                let __line_9 = format!(
                    "callee {} entry at {}",
                    self.decl(callee),
                    self.site(*entry)
                );
                self.push(indent, __line_9);
                self.cancellation_exit("delivery", on_delivery, indent);
            }
            CancellationSuccessor::RetainingCall(call) => {
                self.retaining_call_cancellation(call, indent);
            }
            CancellationSuccessor::ForwardedRetainingCall(call) => {
                self.forwarded_retaining_call_cancellation(call, indent);
            }
        }
    }

    fn retaining_call_cancellation(&mut self, call: &RetainingCallCancellation<'g>, indent: usize) {
        let __line_10 = format!("retaining call callee={}", self.decl(call.callee));
        self.push(indent, __line_10);
        for argument in &call.arguments {
            let __line_11 = format!(
                "argument staged={} parameter={}",
                self.place(&argument.staged),
                self.place(&argument.parameter)
            );
            self.push(indent + 2, __line_11);
        }
        self.push(indent + 2, "body:".to_string());
        self.mir(&call.body, indent + 4);
        let __line_12 = format!("destination={}", self.place(&call.destination));
        self.push(indent + 2, __line_12);
        for backing in &call.possible_backing {
            let __line_13 = format!("possible backing {}", self.place(backing));
            self.push(indent + 2, __line_13);
        }
        self.push(indent + 2, "caller cleanup:".to_string());
        self.cleanups(&call.caller_cleanup, indent + 4);
    }

    fn forwarded_retaining_call_cancellation(
        &mut self,
        call: &ForwardedRetainingCallCancellation<'g>,
        indent: usize,
    ) {
        let __line_14 = format!(
            "forwarded retaining call callee={} leaf checkpoint at {}",
            self.decl(call.callee),
            self.site(call.leaf_checkpoint)
        );
        self.push(indent, __line_14);
        self.push(indent + 2, "body:".to_string());
        self.mir(&call.body, indent + 4);
        let __line_15 = format!(
            "argument staged={} parameter={}",
            self.place(&call.suspended.argument.staged),
            self.place(&call.suspended.argument.parameter)
        );
        self.push(indent + 2, __line_15);
        self.push(indent + 2, "caller cleanup:".to_string());
        self.cleanups(&call.suspended.caller_cleanup, indent + 4);
    }

    fn replacement_interval(&mut self, interval: &ReplacementCancellation<'g>, indent: usize) {
        let __line_16 = format!(
            "replacement implementation={} callee={} entry at {}",
            self.decl(interval.implementation),
            self.decl(interval.callee),
            self.site(interval.entry)
        );
        self.push(indent, __line_16);
        let __line_17 = format!(
            "displacement={} installation={} post install call={} ordinary suffix={}",
            self.block_ref(interval.displacement),
            self.block_ref(interval.installation),
            self.block_ref(interval.post_install_call),
            self.block_ref(interval.ordinary_suffix)
        );
        self.push(indent + 2, __line_17);
        let __line_18 = format!(
            "staged={} installed={}",
            self.place(&interval.staged),
            self.place(&interval.installed)
        );
        self.push(indent + 2, __line_18);
        let deferred_labels = self.disposer_labels(interval.implementation);
        let __line_19 = format!(
            "deferred call={} resume={} defer fields={} operand={} remainder={}",
            ref_in(&deferred_labels, interval.deferred.call),
            ref_in(&deferred_labels, interval.deferred.resume),
            ref_in(&deferred_labels, interval.deferred.defer_fields),
            self.place(&interval.deferred.operand),
            self.place(&interval.deferred.remainder)
        );
        self.push(indent + 2, __line_19);
        self.push(indent + 2, "installed cleanup:".to_string());
        self.cleanups(&interval.installed_cleanup, indent + 4);
    }

    fn disposer_labels(&self, implementation: &DeclarationId) -> Vec<Section> {
        self.report
            .active_disposers()
            .iter()
            .find(|root| matches!(root.owner(), BodyOwner::Declaration(id) if id == implementation))
            .and_then(|root| root.ordinary_mir())
            .map(Self::labels_of)
            .unwrap_or_default()
    }

    fn terminator(&mut self, terminator: &Terminator<'g>, indent: usize) {
        let line = match terminator {
            Terminator::Goto(target) => format!("Goto {}", self.block_ref(*target)),
            Terminator::Branch { yes, no } => format!(
                "Branch yes={} no={}",
                self.block_ref(*yes),
                self.block_ref(*no)
            ),
            Terminator::BranchOn { test, yes, no } => format!(
                "BranchOn test={} yes={} no={}",
                self.place(test),
                self.block_ref(*yes),
                self.block_ref(*no)
            ),
            Terminator::Return => "Return".to_string(),
            Terminator::FinishStartup => "FinishStartup".to_string(),
            Terminator::FinishExpectation => "FinishExpectation".to_string(),
        };
        self.push(indent, line);
    }

    fn option_place(&mut self, place: &Option<Place<'g>>) -> String {
        match place {
            Some(place) => self.place(place),
            None => "None".to_string(),
        }
    }

    fn collection_repr(&self, repr: &CollectionRepresentation<'g>) -> String {
        format!(
            "{} {} {:?}",
            self.decl(&repr.declaration.id),
            self.decl(&repr.element.id),
            repr.storage
        )
    }

    fn collection_provider(&self, provider: &CollectionProvider<'g>) -> String {
        format!(
            "{} {} artifact",
            self.decl(&provider.implementation.id),
            self.decl(&provider.bridge.id)
        )
    }

    fn element_index(&mut self, index: &ElementIndex<Place<'g>>) -> String {
        match index {
            ElementIndex::Literal(literal) => literal.to_string(),
            ElementIndex::Local(place) => self.place(place),
        }
    }

    fn retained_place(&mut self, place: &RetainedPlace<'g>) -> String {
        match place {
            RetainedPlace::Local(place) => format!("Local({})", self.place(place)),
            RetainedPlace::ThroughParameter(place) => {
                format!("ThroughParameter({})", self.place(place))
            }
            RetainedPlace::ThroughTwoHopParameter {
                parameter,
                argument,
            } => format!(
                "ThroughTwoHopParameter parameter={} argument={}",
                self.place(parameter),
                self.place(argument)
            ),
            RetainedPlace::ThroughAlias { descriptor, target } => format!(
                "ThroughAlias descriptor={} target={}",
                self.place(descriptor),
                self.place(target)
            ),
            RetainedPlace::ThroughParameterAlias {
                descriptor,
                parameter,
            } => format!(
                "ThroughParameterAlias descriptor={} parameter={}",
                self.place(descriptor),
                self.place(parameter)
            ),
        }
    }

    fn operation(&mut self, operation: &Operation<'g>, indent: usize) {
        match operation {
            Operation::None => self.push(indent, "None".to_string()),
            Operation::Initialize(place) => {
                let line = format!("Initialize {}", self.place(place));
                self.push(indent, line);
            }
            Operation::Copy { from, into } => {
                let line = format!(
                    "Copy from={} into={}",
                    self.place(from),
                    self.option_place(into)
                );
                self.push(indent, line);
            }
            Operation::Move { from, into } => {
                let line = format!(
                    "Move from={} into={}",
                    self.place(from),
                    self.option_place(into)
                );
                self.push(indent, line);
            }
            Operation::CommitListText {
                elements,
                into,
                backing,
                provider,
            } => {
                let places: Vec<String> = elements.iter().map(|p| self.place(p)).collect();
                let line = format!(
                    "CommitListText elements=[{}] into={} backing={} provider={}",
                    places.join(", "),
                    self.place(into),
                    self.collection_repr(backing),
                    self.collection_repr_artifact(provider)
                );
                self.push(indent, line);
            }
            Operation::CommitListRecordText {
                elements,
                into,
                backing,
                provider,
            } => {
                let places: Vec<String> = elements.iter().map(|p| self.place(p)).collect();
                let line = format!(
                    "CommitListRecordText elements=[{}] into={} backing={} provider={}",
                    places.join(", "),
                    self.place(into),
                    self.collection_repr(backing),
                    self.collection_repr_artifact(provider)
                );
                self.push(indent, line);
            }
            Operation::CommitListI32 {
                elements,
                into,
                backing,
                provider,
            } => {
                let places: Vec<String> = elements.iter().map(|p| self.place(p)).collect();
                let line = format!(
                    "CommitListI32 elements=[{}] into={} backing={} provider={}",
                    places.join(", "),
                    self.place(into),
                    self.collection_repr(backing),
                    self.collection_repr_artifact(provider)
                );
                self.push(indent, line);
            }
            Operation::OpenOwnedListI32 {
                source,
                cursor,
                backing,
                provider,
            } => {
                let line = format!(
                    "OpenOwnedListI32 source={} cursor={} backing={} provider={}",
                    self.place(source),
                    self.place(cursor),
                    self.collection_repr(backing),
                    self.collection_provider(provider)
                );
                self.push(indent, line);
            }
            Operation::AdvanceOwnedListI32 {
                cursor,
                into,
                some,
                none,
                provider,
            } => {
                let line = format!(
                    "AdvanceOwnedListI32 cursor={} into={} some={} none={} provider={}",
                    self.place(cursor),
                    self.option_place(into),
                    self.decl(some),
                    self.decl(none),
                    self.collection_provider(provider)
                );
                self.push(indent, line);
            }
            Operation::OpenOwnedListText {
                source,
                cursor,
                source_backing,
                cursor_backing,
                provider,
            } => {
                let line = format!(
                    "OpenOwnedListText source={} cursor={} source backing={} cursor backing={} provider={}",
                    self.place(source),
                    self.place(cursor),
                    self.collection_repr(source_backing),
                    self.collection_repr(cursor_backing),
                    self.collection_provider(provider)
                );
                self.push(indent, line);
            }
            Operation::AdvanceOwnedListText {
                cursor,
                into,
                some,
                none,
                provider,
            } => {
                let line = format!(
                    "AdvanceOwnedListText cursor={} into={} some={} none={} provider={}",
                    self.place(cursor),
                    self.place(into),
                    self.decl(some),
                    self.decl(none),
                    self.collection_provider(provider)
                );
                self.push(indent, line);
            }
            Operation::OpenOwnedListOptionText {
                source,
                cursor,
                source_backing,
                cursor_backing,
                provider,
            } => {
                let line = format!(
                    "OpenOwnedListOptionText source={} cursor={} source backing={} cursor backing={} provider={}",
                    self.place(source),
                    self.place(cursor),
                    self.collection_repr(source_backing),
                    self.collection_repr(cursor_backing),
                    self.collection_provider(provider)
                );
                self.push(indent, line);
            }
            Operation::AdvanceOwnedListOptionText {
                cursor,
                into,
                some,
                none,
                provider,
            } => {
                let line = format!(
                    "AdvanceOwnedListOptionText cursor={} into={} some={} none={} provider={}",
                    self.place(cursor),
                    self.place(into),
                    self.decl(some),
                    self.decl(none),
                    self.collection_provider(provider)
                );
                self.push(indent, line);
            }
            Operation::OpenOwnedListRecordText {
                source,
                cursor,
                source_backing,
                cursor_backing,
                provider,
            } => {
                let line = format!(
                    "OpenOwnedListRecordText source={} cursor={} source backing={} cursor backing={} provider={}",
                    self.place(source),
                    self.place(cursor),
                    self.collection_repr(source_backing),
                    self.collection_repr(cursor_backing),
                    self.collection_provider(provider)
                );
                self.push(indent, line);
            }
            Operation::AdvanceOwnedListRecordText {
                cursor,
                into,
                some,
                none,
                provider,
            } => {
                let line = format!(
                    "AdvanceOwnedListRecordText cursor={} into={} some={} none={} provider={}",
                    self.place(cursor),
                    self.place(into),
                    self.decl(some),
                    self.decl(none),
                    self.collection_provider(provider)
                );
                self.push(indent, line);
            }
            Operation::Borrow {
                source,
                holder,
                exclusive,
            } => {
                let line = format!(
                    "Borrow source={} holder={} exclusive={exclusive}",
                    self.place(source),
                    self.place(holder)
                );
                self.push(indent, line);
            }
            Operation::Reborrow {
                parent,
                holder,
                exclusive,
            } => {
                let line = format!(
                    "Reborrow parent={} holder={} exclusive={exclusive}",
                    self.place(parent),
                    self.place(holder)
                );
                self.push(indent, line);
            }
            Operation::Dereference(place) => {
                let line = format!("Dereference {}", self.place(place));
                self.push(indent, line);
            }
            Operation::ReadListI32 {
                view,
                backing,
                exclusive,
                index,
                into,
                owner,
                representation,
                provider,
            } => {
                let line = format!(
                    "ReadListI32 view={} backing={} exclusive={exclusive} index={index} into={} owner={} representation={} provider={}",
                    self.place(view),
                    self.place(backing),
                    self.option_place(into),
                    self.decl(owner),
                    self.collection_repr_artifact(representation),
                    self.collection_repr_artifact(provider)
                );
                self.push(indent, line);
            }
            Operation::LookupListElement {
                list,
                index,
                into,
                lookup,
            } => {
                let line = format!(
                    "LookupListElement list={} index={} into={} lookup={}",
                    self.place(list),
                    self.element_index(index),
                    self.place(into),
                    self.decl(lookup)
                );
                self.push(indent, line);
            }
            Operation::EqualI32Literal {
                from,
                literal,
                into,
            } => {
                let line = format!(
                    "EqualI32Literal from={} literal={literal} into={}",
                    self.place(from),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Multiply {
                left,
                literal,
                into,
            } => {
                let line = format!(
                    "CheckedI32Multiply left={} literal={literal} into={}",
                    self.place(left),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Mul { left, right, into } => {
                let line = format!(
                    "CheckedI32Mul left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Add { left, right, into } => {
                let line = format!(
                    "CheckedI32Add left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Sub { left, right, into } => {
                let line = format!(
                    "CheckedI32Sub left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Div { left, right, into } => {
                let line = format!(
                    "CheckedI32Div left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Rem { left, right, into } => {
                let line = format!(
                    "CheckedI32Rem left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::NegateI32 { operand, into } => {
                let line = format!(
                    "NegateI32 operand={} into={}",
                    self.place(operand),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::NotBool { operand, into } => {
                let line = format!(
                    "NotBool operand={} into={}",
                    self.place(operand),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::EqualI32 { left, right, into } => {
                let line = format!(
                    "EqualI32 left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::NotEqualI32 { left, right, into } => {
                let line = format!(
                    "NotEqualI32 left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::LessI32 { left, right, into } => {
                let line = format!(
                    "LessI32 left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::LessEqI32 { left, right, into } => {
                let line = format!(
                    "LessEqI32 left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::GreaterI32 { left, right, into } => {
                let line = format!(
                    "GreaterI32 left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::GreaterEqI32 { left, right, into } => {
                let line = format!(
                    "GreaterEqI32 left={} right={} into={}",
                    self.place(left),
                    self.place(right),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::FormatI32Template { holes, into } => {
                let places: Vec<String> = holes.iter().map(|p| self.place(p)).collect();
                let line = format!(
                    "FormatI32Template holes=[{}] into={}",
                    places.join(", "),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::BorrowStatic { holder, literal } => {
                let line = format!(
                    "BorrowStatic holder={} literal={}",
                    self.place(holder),
                    self.site(*literal)
                );
                self.push(indent, line);
            }
            Operation::CopyReferent { from, into } => {
                let line = format!(
                    "CopyReferent from={} into={}",
                    self.place(from),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::BindBorrowedMember {
                descriptor,
                projection,
                into,
                binding,
            } => {
                let line = format!(
                    "BindBorrowedMember descriptor={} projection={} into={} binding={binding:?}",
                    self.place(descriptor),
                    self.projection(*projection),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::FormClosure {
                closure,
                capture,
                mode,
            } => {
                let line = format!(
                    "FormClosure closure={} capture={} mode={mode:?}",
                    self.site(*closure),
                    self.site(*capture)
                );
                self.push(indent, line);
            }
            Operation::FormScopedValueArrow {
                environment,
                capture,
            } => {
                let line = format!(
                    "FormScopedValueArrow environment={} capture={}",
                    self.place(environment),
                    self.option_place(capture)
                );
                self.push(indent, line);
            }
            Operation::StageScopedValue { from, retirement } => {
                let line = format!(
                    "StageScopedValue from={} retirement={}",
                    self.place(from),
                    self.cleanup_inline(retirement)
                );
                self.push(indent, line);
            }
            Operation::FormClosurePair {
                closure,
                captures,
                mode,
            } => {
                let sites: Vec<String> = captures.iter().map(|s| self.site(*s)).collect();
                let line = format!(
                    "FormClosurePair closure={} captures=[{}] mode={mode:?}",
                    self.site(*closure),
                    sites.join(", ")
                );
                self.push(indent, line);
            }
            Operation::CopyClosure {
                from,
                into,
                origin,
                captures,
            } => {
                let effects: Vec<String> = captures
                    .iter()
                    .map(|c| self.capture_copy_effect(c))
                    .collect();
                let line = format!(
                    "CopyClosure from={} into={} origin={} captures=[{}]",
                    self.place(from),
                    self.place(into),
                    self.site(*origin),
                    effects.join(", ")
                );
                self.push(indent, line);
            }
            Operation::Call {
                callee,
                arguments,
                into,
            } => {
                let places: Vec<String> = arguments.iter().map(|p| self.place(p)).collect();
                let line = format!(
                    "Call callee={} arguments=[{}] into={}",
                    self.decl(callee),
                    places.join(", "),
                    self.option_place(into)
                );
                self.push(indent, line);
            }
            Operation::WriteLine { text } => {
                let line = format!("WriteLine text={}", self.place(text));
                self.push(indent, line);
            }
            Operation::Panic { message } => {
                let line = format!("Panic message={}", self.place(message));
                self.push(indent, line);
            }
            Operation::AppendText { target, text } => {
                let line = format!(
                    "AppendText target={} text={}",
                    self.place(target),
                    self.place(text)
                );
                self.push(indent, line);
            }
            Operation::CallCallableTransfer {
                callee,
                argument,
                into,
                layout,
                body,
            } => {
                let line = format!(
                    "CallCallableTransfer callee={} argument={} into={} layout={}",
                    self.decl(callee),
                    self.place(argument),
                    self.place(into),
                    self.callable_layout(layout)
                );
                self.push(indent, line);
                self.push(indent + 2, "body:".to_string());
                self.mir(body, indent + 4);
            }
            Operation::CallListArrows {
                implementation,
                body,
                slots,
            } => {
                let line = format!(
                    "CallListArrows implementation={} body={}",
                    self.decl(implementation),
                    self.site(*body)
                );
                self.push(indent, line);
                for (index, frame) in slots.iter().enumerate() {
                    let __line_20 = format!("slot {index}:");
                    self.push(indent + 2, __line_20);
                    self.list_arrow_frame(frame, indent + 4);
                }
            }
            Operation::ScopedJoin(proof) => {
                let line = format!(
                    "ScopedJoin family={} implementation={} bridge={}",
                    self.decl(proof.family),
                    self.decl(proof.implementation),
                    self.decl(proof.bridge)
                );
                self.push(indent, line);
                for (index, frame) in proof.frames.iter().enumerate() {
                    let __line_21 = format!("frame {index}:");
                    self.push(indent + 2, __line_21);
                    self.scoped_join_frame(frame, indent + 4);
                }
                for entry in &proof.entries {
                    self.join_entry(entry, indent + 2);
                }
                for wait in &proof.waiting {
                    self.join_wait(wait, indent + 2);
                }
                if !proof.before_commit.is_empty() {
                    self.push(indent + 2, "before commit:".to_string());
                    self.cleanups(&proof.before_commit, indent + 4);
                }
                self.push(indent + 2, "parent exit:".to_string());
                self.cancellation_exit("exit", &proof.parent_exit, indent + 4);
            }
            Operation::CallScalarCopy {
                implementation,
                argument,
                into,
            } => {
                let line = format!(
                    "CallScalarCopy implementation={} argument={} into={}",
                    self.decl(implementation),
                    self.place(argument),
                    self.option_place(into)
                );
                self.push(indent, line);
            }
            Operation::DisposeText { operand, element } => {
                let line = format!(
                    "DisposeText operand={} element={}",
                    self.place(operand),
                    self.text_element_disposal(element)
                );
                self.push(indent, line);
            }
            Operation::CallScalarDispose {
                implementation,
                operand,
            } => {
                let line = format!(
                    "CallScalarDispose implementation={} operand={}",
                    self.decl(implementation),
                    self.place(operand)
                );
                self.push(indent, line);
            }
            Operation::CallBorrowingRecord {
                callee,
                argument,
                into,
            } => {
                let line = format!(
                    "CallBorrowingRecord callee={} argument={} into={}",
                    self.decl(callee),
                    self.place(argument),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::CallExclusiveView {
                callee,
                argument,
                into,
            } => {
                let line = format!(
                    "CallExclusiveView callee={} argument={} into={}",
                    self.decl(callee),
                    self.place(argument),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::CallIntoTemporary {
                callee,
                arguments,
                into,
            } => {
                let places: Vec<String> = arguments.iter().map(|p| self.place(p)).collect();
                let line = format!(
                    "CallIntoTemporary callee={} arguments=[{}] into={}",
                    self.decl(callee),
                    places.join(", "),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::InvokeClosurePair {
                receiver,
                origin,
                into,
            } => {
                let line = format!(
                    "InvokeClosurePair receiver={} origin={} into={}",
                    self.place(receiver),
                    self.site(*origin),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::InvokeDeclaredOnce {
                callee,
                formal,
                invocation,
                argument,
                origin,
                into,
            } => {
                let line = format!(
                    "InvokeDeclaredOnce callee={} formal={} invocation={} argument={} origin={} into={}",
                    self.decl(callee),
                    self.site(*formal),
                    self.site(*invocation),
                    self.place(argument),
                    self.site(*origin),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::InvokeDeclaredShared {
                callee,
                formal,
                invocation,
                argument,
                receiver,
                origin,
                into,
            } => {
                let line = format!(
                    "InvokeDeclaredShared callee={} formal={} invocation={} argument={} receiver={} origin={} into={}",
                    self.decl(callee),
                    self.site(*formal),
                    self.site(*invocation),
                    self.place(argument),
                    self.place(receiver),
                    self.site(*origin),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::InvokeReadOnlyClosurePair {
                receiver,
                origin,
                into,
            } => {
                let line = format!(
                    "InvokeReadOnlyClosurePair receiver={} origin={} into={}",
                    self.place(receiver),
                    self.site(*origin),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::InvokeMutableI32Cell {
                receiver,
                origin,
                field,
                addend,
                into,
            } => {
                let line = format!(
                    "InvokeMutableI32Cell receiver={} origin={} field={} addend={addend} into={}",
                    self.place(receiver),
                    self.site(*origin),
                    self.site(*field),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::CallRetaining {
                callee,
                destination,
                input,
            } => {
                let line = format!(
                    "CallRetaining callee={} destination={} input={}",
                    self.decl(callee),
                    self.retained_place(destination),
                    self.place(input)
                );
                self.push(indent, line);
            }
            Operation::CallRetainingNoInput {
                callee,
                destination,
            } => {
                let line = format!(
                    "CallRetainingNoInput callee={} destination={}",
                    self.decl(callee),
                    self.retained_place(destination)
                );
                self.push(indent, line);
            }
            Operation::CallRetainingPair {
                callee,
                destination,
                inputs,
            } => {
                let places: Vec<String> = inputs.iter().map(|p| self.place(p)).collect();
                let line = format!(
                    "CallRetainingPair callee={} destination={} inputs=[{}]",
                    self.decl(callee),
                    self.retained_place(destination),
                    places.join(", ")
                );
                self.push(indent, line);
            }
            Operation::CallRetainingWithBool {
                callee,
                destination,
                arguments,
                input,
                second_input,
            } => {
                let places: Vec<String> = arguments.iter().map(|p| self.place(p)).collect();
                let line = format!(
                    "CallRetainingWithBool callee={} destination={} arguments=[{}] input={} second input={}",
                    self.decl(callee),
                    self.retained_place(destination),
                    places.join(", "),
                    self.place(input),
                    self.option_place(second_input)
                );
                self.push(indent, line);
            }
            Operation::CallRetainingWithOptionBool {
                callee,
                destination,
                arguments,
                into,
            } => {
                let places: Vec<String> = arguments.iter().map(|p| self.place(p)).collect();
                let line = format!(
                    "CallRetainingWithOptionBool callee={} destination={} arguments=[{}] into={}",
                    self.decl(callee),
                    self.retained_place(destination),
                    places.join(", "),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::TestVariant { operand, success } => {
                let line = format!(
                    "TestVariant operand={} success={}",
                    self.place(operand),
                    self.decl(success)
                );
                self.push(indent, line);
            }
            Operation::CopyOptionPayload { operand, into } => {
                let line = format!(
                    "CopyOptionPayload operand={} into={}",
                    self.place(operand),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::TakeOptionPayload { operand, into } => {
                let line = format!(
                    "TakeOptionPayload operand={} into={}",
                    self.place(operand),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::EndEmptyOption(place) => {
                let line = format!("EndEmptyOption {}", self.place(place));
                self.push(indent, line);
            }
            Operation::ConstructVariant {
                variant,
                payload,
                into,
            } => {
                let line = format!(
                    "ConstructVariant variant={} payload={} into={}",
                    self.decl(variant),
                    self.option_place(payload),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::ConstructResultError {
                constructor,
                variant,
                wrapper,
                payload,
                into,
            } => {
                let line = format!(
                    "ConstructResultError constructor={} variant={} wrapper={} payload={} into={}",
                    self.decl(constructor),
                    self.decl(variant),
                    self.decl(wrapper),
                    self.place(payload),
                    self.place(into)
                );
                self.push(indent, line);
            }
            Operation::TakeResultSuccess { operand, into } => {
                let line = format!(
                    "TakeResultSuccess operand={} into={}",
                    self.place(operand),
                    self.option_place(into)
                );
                self.push(indent, line);
            }
            Operation::ForwardResultFailure {
                operand,
                into,
                variant,
                wrapper,
            } => {
                let line = format!(
                    "ForwardResultFailure operand={} into={} variant={} wrapper={}",
                    self.place(operand),
                    self.place(into),
                    self.decl(variant),
                    self.decl(wrapper)
                );
                self.push(indent, line);
            }
            Operation::DropResultFailure {
                operand,
                variant,
                wrapper,
                storage_source: _,
            } => {
                let line = format!(
                    "DropResultFailure operand={} variant={} wrapper={}",
                    self.place(operand),
                    self.decl(variant),
                    self.decl(wrapper)
                );
                self.push(indent, line);
            }
            Operation::WrapResultFailure {
                operand,
                payload,
                into,
                variant,
                wrapper,
                origin,
                cause_display,
            } => {
                let line = format!(
                    "WrapResultFailure operand={} payload={} into={} variant={} wrapper={} origin={} cause display={}",
                    self.place(operand),
                    self.place(payload),
                    self.place(into),
                    self.decl(variant),
                    self.decl(wrapper),
                    self.collapsed(origin.bytes()),
                    self.decl(cause_display)
                );
                self.push(indent, line);
            }
            Operation::Dispose { callee, operand } => {
                let line = format!(
                    "Dispose callee={} operand={}",
                    self.decl(callee),
                    self.place(operand)
                );
                self.push(indent, line);
            }
            Operation::EndDescriptor { operand } => {
                let line = format!("EndDescriptor operand={}", self.place(operand));
                self.push(indent, line);
            }
            Operation::Install { target, incoming } => {
                let line = format!(
                    "Install target={} incoming={}",
                    self.place(target),
                    self.place(incoming)
                );
                self.push(indent, line);
            }
            Operation::CopyThrough { descriptor, into } => {
                let line = format!(
                    "CopyThrough descriptor={} into={}",
                    self.place(descriptor),
                    self.option_place(into)
                );
                self.push(indent, line);
            }
            Operation::InstallThrough {
                descriptor,
                incoming,
            } => {
                let line = format!(
                    "InstallThrough descriptor={} incoming={}",
                    self.place(descriptor),
                    self.place(incoming)
                );
                self.push(indent, line);
            }
            Operation::InstallThroughTwoHop {
                parameter,
                incoming,
            } => {
                let line = format!(
                    "InstallThroughTwoHop parameter={} incoming={}",
                    self.place(parameter),
                    self.place(incoming)
                );
                self.push(indent, line);
            }
            Operation::Export(place) => {
                let line = format!("Export {}", self.place(place));
                self.push(indent, line);
            }
            Operation::Drop(place) => {
                let line = format!("Drop {}", self.place(place));
                self.push(indent, line);
            }
            Operation::DropCapture { closure, field } => {
                let line = format!(
                    "DropCapture closure={} field={}",
                    self.site(*closure),
                    self.site(*field)
                );
                self.push(indent, line);
            }
            Operation::Cleanup(cleanups) => {
                if cleanups.is_empty() {
                    self.push(indent, "Cleanup []".to_string());
                } else {
                    self.push(indent, "Cleanup".to_string());
                    self.cleanups(cleanups, indent + 2);
                }
            }
        }
    }

    fn cleanup_inline(&mut self, cleanup: &Cleanup<'g>) -> String {
        let mut saved = self.lines.len();
        self.cleanup(cleanup, 0);
        let line = self.lines.split_off(saved).join("; ");
        let _ = &mut saved;
        line
    }

    fn list_arrow_frame(&mut self, frame: &ListArrowFrame<'g>, indent: usize) {
        let __line_22 = format!(
            "origin={} invocation={} body site={}",
            self.site(frame.origin),
            self.site(frame.invocation),
            self.site(frame.body_site)
        );
        self.push(indent, __line_22);
        let __line_23 = format!(
            "environment={} capture={} backing={} incoming backing={} result={}",
            self.place(&frame.environment),
            self.place(&frame.capture),
            self.place(&frame.backing),
            self.place(&frame.incoming_backing),
            self.place(&frame.result)
        );
        self.push(indent, __line_23);
        self.push(indent + 2, "body:".to_string());
        self.mir(&frame.body, indent + 4);
    }

    fn scoped_join_frame(&mut self, frame: &ScopedJoinFrame<'g>, indent: usize) {
        let __line_24 = format!(
            "origin={} invocation={} body site={}",
            self.site(frame.origin),
            self.site(frame.invocation),
            self.site(frame.body_site)
        );
        self.push(indent, __line_24);
        let __line_25 = format!(
            "environment={} capture={} backing={} incoming list backing={} exclusive={} result={}",
            self.place(&frame.environment),
            self.option_place(&frame.capture),
            self.option_place(&frame.backing),
            self.option_place(&frame.incoming_list_backing),
            frame.exclusive,
            self.place(&frame.result)
        );
        self.push(indent, __line_25);
        let __line_26 = format!(
            "value={} result origin={}",
            frame.value,
            frame
                .result_origin
                .map(|s| self.site(s))
                .unwrap_or_else(|| "None".to_string())
        );
        self.push(indent, __line_26);
        self.push(indent + 2, "body:".to_string());
        self.mir(&frame.body, indent + 4);
    }

    fn join_entry(&mut self, entry: &JoinEntry<'g>, indent: usize) {
        let __line_27 = format!(
            "entry delivery={:?} yielded={}",
            entry.delivery, entry.yielded
        );
        self.push(indent, __line_27);
        self.join_next(&entry.next, indent + 2);
    }

    fn join_wait(&mut self, wait: &JoinWait<'g>, indent: usize) {
        let __line_28 = format!(
            "wait delivery={:?} deferred={} children={:?} stop requested={:?} initialized results={:?}",
            wait.delivery,
            wait.deferred,
            wait.children,
            wait.stop_requested,
            wait.initialized_results
        );
        self.push(indent, __line_28);
        for (name, list) in [
            ("retained backings", &wait.retained_backings),
            ("environment backings", &wait.environment_backings),
            ("exclusive backings", &wait.exclusive_backings),
            ("retained results", &wait.retained_results),
        ] {
            let places: Vec<String> = list.iter().map(|p| self.option_place(p)).collect();
            let __line_29 = format!("{name}=[{}]", places.join(", "));
            self.push(indent + 2, __line_29);
        }
        for (event, next) in &wait.successors {
            let __line_30 = format!("{event:?}:");
            self.push(indent + 2, __line_30);
            self.join_next(next, indent + 4);
        }
    }

    fn join_next(&mut self, next: &JoinNext<'g>, indent: usize) {
        match next {
            JoinNext::Waiting(index) => {
                let line = format!("waiting {index}");
                self.push(indent, line);
            }
            JoinNext::Publish {
                delivery,
                transfers,
                retained_results,
            } => {
                let pairs: Vec<String> = transfers
                    .iter()
                    .map(|(actual, member)| {
                        format!("({},{})", self.place(actual), self.place(member))
                    })
                    .collect();
                let retained: Vec<String> = retained_results
                    .iter()
                    .map(|p| self.option_place(p))
                    .collect();
                let __line_32 = format!(
                    "publish delivery={delivery:?} transfers=[{}] retained results=[{}]",
                    pairs.join(", "),
                    retained.join(", ")
                );
                self.push(indent, __line_32);
            }
            JoinNext::Cancel { retired } => {
                self.push(indent, "cancel".to_string());
                for cleanup in retired.iter().flatten() {
                    self.cleanup(cleanup, indent + 2);
                }
            }
            JoinNext::CancelBeforeCommit => self.push(indent, "cancel before commit".to_string()),
        }
    }

    fn collection_repr_artifact(&self, _artifact: &CollectionArtifact<'g>) -> String {
        "artifact".to_string()
    }

    fn rejected(
        &mut self,
        name: &str,
        finding_id: usize,
        via_call: Option<&RetainingCallSite<'g>>,
    ) {
        let code = self
            .report
            .findings()
            .get(finding_id)
            .map(|finding| finding.code())
            .unwrap_or("unknown");
        let mut line = format!("{name} rejected finding {code}");
        if let Some(call) = via_call {
            line.push_str(&format!(
                " via block={} at {} callee {}",
                self.block_ref(call.block),
                self.site(call.site),
                self.root_at(call.callee_root)
            ));
        }
        self.push(0, line);
    }

    fn root_at(&self, index: usize) -> String {
        let roots = self.report.roots();
        let root = roots.get(index).expect("a root of this report");
        let disposer = self
            .report
            .active_disposers()
            .iter()
            .any(|other| std::ptr::eq(other, root));
        self.root_name(root.site().module, root.owner(), disposer)
    }

    fn enabled_frame(&mut self, delivery: &Delivery<'g, Cancellation<'g>>) {
        match delivery {
            Delivery::Unresolved => self.push(0, "enabled frame unresolved".to_string()),
            Delivery::Proved(proof) => {
                self.push(0, "enabled frame proved".to_string());
                self.cancellation_proof(proof, 2);
            }
            Delivery::Rejected {
                finding_id,
                via_call,
            } => self.rejected("enabled frame", *finding_id, via_call.as_ref()),
        }
    }

    fn selected_call(&mut self, delivery: &Delivery<'g, Box<GraphRetainingCall<'g>>>) {
        match delivery {
            Delivery::Unresolved => self.push(0, "selected call unresolved".to_string()),
            Delivery::Proved(call) => {
                self.push(0, "selected call proved".to_string());
                self.graph_retaining_call(call, 2);
            }
            Delivery::Rejected {
                finding_id,
                via_call,
            } => self.rejected("selected call", *finding_id, via_call.as_ref()),
        }
    }

    fn forwarded_call(&mut self, delivery: &Delivery<'g, Box<GraphForwardedRetainingCall<'g>>>) {
        match delivery {
            Delivery::Unresolved => self.push(0, "forwarded call unresolved".to_string()),
            Delivery::Proved(call) => {
                self.push(0, "forwarded call proved".to_string());
                self.graph_forwarded_retaining_call(call, 2);
            }
            Delivery::Rejected {
                finding_id,
                via_call,
            } => self.rejected("forwarded call", *finding_id, via_call.as_ref()),
        }
    }

    fn replacement_delivery(&mut self, delivery: &Delivery<'g, Box<ReplacementCancellation<'g>>>) {
        match delivery {
            Delivery::Unresolved => self.push(0, "replacement unresolved".to_string()),
            Delivery::Proved(interval) => {
                self.push(0, "replacement proved".to_string());
                self.replacement_interval(interval, 2);
            }
            Delivery::Rejected {
                finding_id,
                via_call,
            } => self.rejected("replacement", *finding_id, via_call.as_ref()),
        }
    }

    fn graph_retaining_call(&mut self, call: &GraphRetainingCall<'g>, indent: usize) {
        let __line_33 = format!(
            "call block={} at {} callee {}",
            self.block_ref(call.call.block),
            self.site(call.call.site),
            self.root_at(call.call.callee_root)
        );
        self.push(indent, __line_33);
        let __line_34 = format!("caller entry at {}", self.site(call.caller_entry_site));
        self.push(indent + 2, __line_34);
        self.cancellation_exit(
            "caller entry delivery",
            &call.on_caller_entry_delivery,
            indent + 2,
        );
        self.suspended_retaining_frame(&call.suspended, indent + 2);
    }

    fn suspended_retaining_frame(&mut self, frame: &SuspendedRetainingFrame<'g>, indent: usize) {
        for argument in &frame.arguments {
            let __line_35 = format!(
                "argument staged={} parameter={}",
                self.place(&argument.staged),
                self.place(&argument.parameter)
            );
            self.push(indent, __line_35);
        }
        let __line_36 = format!("destination={}", self.place(&frame.destination));
        self.push(indent, __line_36);
        for backing in &frame.possible_backing {
            let __line_37 = format!("possible backing {}", self.place(backing));
            self.push(indent, __line_37);
        }
        self.push(indent, "caller cleanup:".to_string());
        self.cleanups(&frame.caller_cleanup, indent + 2);
    }

    fn graph_forwarded_retaining_call(
        &mut self,
        call: &GraphForwardedRetainingCall<'g>,
        indent: usize,
    ) {
        let __line_38 = format!(
            "call block={} at {} callee {}",
            self.block_ref(call.call.block),
            self.site(call.call.site),
            self.root_at(call.call.callee_root)
        );
        self.push(indent, __line_38);
        let __line_39 = format!("caller entry at {}", self.site(call.caller_entry_site));
        self.push(indent + 2, __line_39);
        self.cancellation_exit(
            "caller entry delivery",
            &call.on_caller_entry_delivery,
            indent + 2,
        );
        let __line_40 = format!("leaf checkpoint at {}", self.site(call.leaf_checkpoint));
        self.push(indent + 2, __line_40);
        let __line_41 = format!(
            "argument staged={} parameter={}",
            self.place(&call.suspended.argument.staged),
            self.place(&call.suspended.argument.parameter)
        );
        self.push(indent + 2, __line_41);
        self.push(indent + 2, "caller cleanup:".to_string());
        self.cleanups(&call.suspended.caller_cleanup, indent + 4);
    }

    fn dependency(&mut self, dependency: &Dependency<'g>) {
        let __line_42 = format!(
            "dependency {} {} at {}",
            self.contract(&dependency.contract),
            self.decl(dependency.declaration),
            self.site(dependency.site)
        );
        self.push(0, __line_42);
    }

    fn contract(&self, contract: &DependencyContract<'g>) -> String {
        match contract {
            DependencyContract::OrdinaryCall => "OrdinaryCall".to_string(),
            DependencyContract::CallableTransfer(layout) => {
                format!("CallableTransfer {}", self.callable_layout(layout))
            }
            DependencyContract::SynchronousListArrows {
                body: _,
                arrow_bodies: _,
            } => "SynchronousListArrows".to_string(),
            DependencyContract::DeclaredOnceInvocation {
                invocation: _,
                origin: _,
            } => "DeclaredOnceInvocation".to_string(),
            DependencyContract::DeclaredSharedInvocation {
                invocation: _,
                origin: _,
            } => "DeclaredSharedInvocation".to_string(),
            DependencyContract::ScopedJoin {
                bridge,
                arrow_bodies: _,
            } => {
                format!("ScopedJoin bridge={}", self.decl(bridge))
            }
            DependencyContract::DeclaredSignature => "DeclaredSignature".to_string(),
            DependencyContract::ActiveDisposer => "ActiveDisposer".to_string(),
            DependencyContract::BuiltinDispose => "BuiltinDispose".to_string(),
            DependencyContract::ProtectedRelease { entry } => {
                format!("ProtectedRelease entry={}", self.decl(entry))
            }
            DependencyContract::ListI32Disposal { bridge } => {
                format!("ListI32Disposal bridge={}", self.decl(bridge))
            }
            DependencyContract::ListElementDisposal { bridge, element } => format!(
                "ListElementDisposal bridge={} element={}",
                self.decl(bridge),
                self.element_disposal(element)
            ),
            DependencyContract::ListLookup { bridge } => {
                format!("ListLookup bridge={}", self.decl(bridge))
            }
            DependencyContract::ListI32Iteration { operation, bridge } => format!(
                "ListI32Iteration operation={} bridge={}",
                operation.rust_item(),
                self.decl(bridge)
            ),
            DependencyContract::ListTextCollection { operation, bridge } => format!(
                "ListTextCollection operation={} bridge={}",
                operation.rust_item(),
                self.decl(bridge)
            ),
            DependencyContract::ListTextElementDisposal { bridge } => {
                format!("ListTextElementDisposal bridge={}", self.decl(bridge))
            }
            DependencyContract::ListOptionTextCollection { operation, bridge } => format!(
                "ListOptionTextCollection operation={} bridge={}",
                operation.rust_item(),
                self.decl(bridge)
            ),
            DependencyContract::OptionTextElementDisposal { some, none, bridge } => format!(
                "OptionTextElementDisposal some={} none={} bridge={}",
                self.decl(some),
                self.decl(none),
                self.decl(bridge)
            ),
            DependencyContract::ListRecordTextCollection { operation, bridge } => format!(
                "ListRecordTextCollection operation={} bridge={}",
                operation.rust_item(),
                self.decl(bridge)
            ),
            DependencyContract::RecordTextElementDisposal { record, bridge } => format!(
                "RecordTextElementDisposal record={} bridge={}",
                self.decl(record),
                self.decl(bridge)
            ),
            DependencyContract::ResultConstructor => "ResultConstructor".to_string(),
            DependencyContract::FreshResultConstructor {
                variant,
                wrapper,
                storage_source: _,
            } => {
                format!(
                    "FreshResultConstructor variant={} wrapper={}",
                    self.decl(variant),
                    self.decl(wrapper)
                )
            }
            DependencyContract::FreshResultErrorDisposal {
                origin: _,
                variant,
                storage_source: _,
            } => {
                format!("FreshResultErrorDisposal variant={}", self.decl(variant))
            }
            DependencyContract::RetainedErrorDisplay => "RetainedErrorDisplay".to_string(),
        }
    }

    fn finish(self) -> String {
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, place) in self.places.iter().enumerate() {
            groups.entry(place.text.clone()).or_default().push(index);
        }
        let mut resolved: Vec<String> = self.places.iter().map(|p| p.text.clone()).collect();
        for (text, members) in groups {
            let mut identities: Vec<(&Identity, (usize, usize))> = Vec::new();
            for &index in &members {
                let place = &self.places[index];
                if !identities
                    .iter()
                    .any(|(identity, _)| *identity == &place.identity)
                {
                    identities.push((&place.identity, place.sort));
                }
            }
            if identities.len() < 2 {
                continue;
            }
            identities.sort_by_key(|(_, sort)| *sort);
            for (rank, (identity, _)) in identities.iter().enumerate() {
                let name = if rank == 0 {
                    text.clone()
                } else {
                    format!("{text}#{}", rank + 1)
                };
                for &index in members
                    .iter()
                    .filter(|index| self.places[**index].identity == **identity)
                {
                    resolved[index] = name.clone();
                }
            }
        }
        let mut out = String::new();
        for line in &self.lines {
            let mut rest = line.as_str();
            while let Some(start) = rest.find(TOKEN) {
                out.push_str(&rest[..start]);
                let after = &rest[start + TOKEN.len_utf8()..];
                let Some(end) = after.find(TOKEN) else {
                    out.push_str(after);
                    rest = "";
                    break;
                };
                let index: usize = after[..end].parse().expect("a place token index");
                out.push_str(&resolved[index]);
                rest = &after[end + TOKEN.len_utf8()..];
            }
            out.push_str(rest);
            out.push('\n');
        }
        out
    }
}
