use super::*;
use crate::loader::{self, DeclarationKind};
use crate::parser::NodeKind;
use std::collections::{BTreeMap, BTreeSet};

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

/// Print one finding as a single line: its code and the source text of both
/// its sites, plus the delivery site when a cancellation escape exposes the
/// stored reference, without positions. The text depends only on the analyzed
/// program, so a comment-only source edit leaves it unchanged, and it charges
/// no budget.
pub fn print_finding(
    graph: &loader::Graph,
    report: &GraphReport<'_>,
    finding: &Finding<'_>,
) -> String {
    let printer = Printer::new(graph, report);
    let mut line = format!(
        "finding {} site={} related={}",
        finding.code(),
        printer.site_text_full(finding.site),
        printer.site_text_full(finding.related)
    );
    if let Some(delivery) = finding.cancellation_delivery {
        line.push_str(&format!(" delivery={}", printer.site_text_full(delivery)));
    }
    line
}

const TOKEN: char = '\u{1}';

#[derive(PartialEq, Eq, Clone)]
struct Identity(ModuleKey, usize);

struct TextToken {
    identity: Option<Identity>,
    sort: (usize, usize),
    base: String,
    owner: Option<String>,
    suffix: String,
}

struct Printer<'g, 'a> {
    graph: &'a loader::Graph,
    report: &'a GraphReport<'g>,
    lines: Vec<String>,
    tokens: Vec<TextToken>,
    labels: Vec<Section>,
    home: Option<(ModuleKey, Option<DeclarationId>)>,
}

impl<'g, 'a> Printer<'g, 'a> {
    fn new(graph: &'a loader::Graph, report: &'a GraphReport<'g>) -> Self {
        Self {
            graph,
            report,
            lines: Vec::new(),
            tokens: Vec::new(),
            labels: Vec::new(),
            home: None,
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

    fn token(
        &mut self,
        identity: Option<Identity>,
        sort: (usize, usize),
        base: String,
        owner: Option<String>,
        suffix: String,
    ) -> String {
        let index = self.tokens.len();
        self.tokens.push(TextToken {
            identity,
            sort,
            base,
            owner,
            suffix,
        });
        format!("{TOKEN}{index}{TOKEN}")
    }

    fn module_tag(&self, key: &ModuleKey) -> String {
        match key.origin {
            Origin::Application => key.path.clone(),
            Origin::Standard => format!("std/{}", key.path),
        }
    }

    fn token_source(&self, module: &loader::Module, span: &Span) -> String {
        self.token_source_text(module, span.start(), span.end())
    }

    fn token_source_text(&self, module: &loader::Module, start: usize, end: usize) -> String {
        let comparisons = self.comparison_spans(module);
        let mut text = String::new();
        let mut open = false;
        for token in &module.syntax.lexed.tokens {
            if token.span.start() >= start && token.span.end() <= end {
                let piece = self.escape(token.span.bytes());
                let comparison = comparisons.contains(&token.span.start());
                let tight = if piece.starts_with([',', ';']) {
                    true
                } else if text.ends_with(',') {
                    false
                } else if open
                    || (!comparison && matches!(piece.as_str(), "<" | ">" | ">>"))
                    || (!comparison && piece.as_str() == ":")
                {
                    true
                } else {
                    text.ends_with(['.', '(', '[']) || piece.starts_with(['.', ')', ']', '('])
                };
                if !text.is_empty() && !tight {
                    text.push(' ');
                }
                text.push_str(&piece);
                open = !comparison && matches!(piece.as_str(), "<" | "&" | "&&");
            }
        }
        text
    }

    fn comparison_spans(&self, module: &loader::Module) -> BTreeSet<usize> {
        let mut set = BTreeSet::new();
        for node in &module.syntax.nodes {
            if let NodeKind::Binary(operator) = &node.kind
                && matches!(
                    *operator,
                    "&" | "&&" | "<" | ">" | "<=" | ">=" | "<<" | ">>"
                )
                && node.children.len() == 2
            {
                let after = module.syntax.nodes[node.children[0]].span.end();
                let before = module.syntax.nodes[node.children[1]].span.start();
                for token in &module.syntax.lexed.tokens {
                    if token.span.end() <= after {
                        continue;
                    }
                    if token.span.start() >= before {
                        break;
                    }
                    if token.span.bytes() == operator.as_bytes() {
                        set.insert(token.span.start());
                    }
                }
            }
        }
        set
    }

    fn implementation_header(&self, module: &loader::Module, decl: &loader::Declaration) -> String {
        let impl_entry = self
            .graph
            .implementations()
            .iter()
            .find(|entry| entry.declaration == decl.id);
        let entry = impl_entry.expect("an implementation declaration has its implementation entry");
        let body_start = module.syntax.nodes[entry.body_node].span.start();
        let mut start = decl.span.start();
        for token in &module.syntax.lexed.tokens {
            if token.span.start() >= start && token.span.end() <= body_start {
                if token.span.bytes() == b"implement" {
                    start = token.span.end();
                }
                break;
            }
        }
        self.token_source_text(module, start, body_start)
    }

    fn escape(&self, bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes);
        let mut out = String::new();
        for ch in text.chars() {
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
        out
    }

    fn site(&mut self, site: Site<'g>) -> String {
        let module = self.module(site.module);
        let base = format!(
            "{} {}",
            self.module_tag(site.module),
            self.token_source(module, site.span)
        );
        let identity = Identity(site.module.clone(), site.node);
        let sort = (site.span.start(), site.node);
        self.token(Some(identity), sort, base, None, String::new())
    }

    fn declaration_name(&self, key: &ModuleKey, id: &DeclarationId) -> String {
        let module = self.module(key);
        let declaration = module.declarations.iter().find(|d| &d.id == id);
        match id.kind {
            DeclarationKind::Implementation => {
                let base = "Implementation".to_string();
                let header = declaration
                    .map(|d| self.implementation_header(module, d))
                    .expect("the implementation declaration is in its module");
                let group: Vec<usize> = module
                    .declarations
                    .iter()
                    .enumerate()
                    .filter(|(_, other)| {
                        other.id.kind == DeclarationKind::Implementation
                            && declaration.map(|d| self.implementation_header(module, d))
                                == Some(self.implementation_header(module, other))
                    })
                    .map(|(index, _)| index)
                    .collect();
                self.ordinal(&base, &header, group, id, module)
            }
            DeclarationKind::Expectation => {
                let text = declaration
                    .map(|d| self.token_source_text(module, d.span.start(), d.span.end()))
                    .expect("the expectation declaration is in its module");
                let group: Vec<usize> = module
                    .declarations
                    .iter()
                    .enumerate()
                    .filter(|(_, other)| {
                        other.id.kind == DeclarationKind::Expectation
                            && self.token_source_text(module, other.span.start(), other.span.end())
                                == text
                    })
                    .map(|(index, _)| index)
                    .collect();
                let mut name = format!("Expectation:{text}");
                if group.len() > 1 {
                    let ordinal = group
                        .iter()
                        .position(|&index| &module.declarations[index].id == id)
                        .expect("the declaration is among its equals");
                    name = format!("{name}#{}", ordinal + 1);
                }
                name
            }
            _ => {
                let declaration = declaration.expect("the declaration is in its module");
                match &declaration.name {
                    Some(name) => format!("{:?}:{}", declaration.id.kind, name),
                    None => format!("{:?}", declaration.id.kind),
                }
            }
        }
    }

    fn ordinal(
        &self,
        base: &str,
        text: &str,
        group: Vec<usize>,
        id: &DeclarationId,
        module: &loader::Module,
    ) -> String {
        if group.len() < 2 {
            return format!("{base}:{text}");
        }
        let ordinal = group
            .iter()
            .position(|&index| &module.declarations[index].id == id)
            .expect("the declaration is among its equals");
        format!("{base}:{text}#{}", ordinal + 1)
    }

    fn decl(&self, id: &DeclarationId) -> String {
        format!(
            "{}#{}",
            self.module_tag(&id.module),
            self.declaration_name(&id.module, id)
        )
    }

    fn root_name(&mut self, root: &RootReport<'g>, disposer: bool) -> String {
        let RootReport {
            unresolved: _,
            site,
            owner,
            ordinary_completion: _,
            blocked_at: _,
            own_blocked: _,
            ordinary_mir: _,
            enabled_frame: _,
            selected_call: _,
            forwarded_call: _,
            replacement: _,
            dependencies: _,
        } = root;
        let name = match owner {
            BodyOwner::Startup => format!("{}#Startup", self.module_tag(site.module)),
            BodyOwner::Declaration(id) => format!(
                "{}#{}",
                self.module_tag(&id.module),
                self.declaration_name(&id.module, id)
            ),
        };
        if disposer {
            format!("disposer {name}")
        } else {
            name
        }
    }

    fn place(&mut self, key: &ModuleKey, node: usize, steps: &[Projection<'g>]) -> String {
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
        let base = if named {
            self.token_source(module, &module.syntax.nodes[node].span)
        } else if binder {
            match module.syntax.nodes[node].children.iter().find(|&&child| {
                matches!(
                    module.syntax.nodes[child].kind,
                    NodeKind::Name | NodeKind::NamePattern | NodeKind::Wildcard
                )
            }) {
                Some(&child) => self.token_source(module, &module.syntax.nodes[child].span),
                None => {
                    let text = self.token_source(module, &module.syntax.nodes[node].span);
                    format!("<{text}>")
                }
            }
        } else {
            let text = self.token_source(module, &module.syntax.nodes[node].span);
            format!("<{text}>")
        };
        let owner = if let Some(home) = self.home.as_ref() {
            let place = Self::place_owner(module, node);
            if home.0 != *key || place != home.1 {
                Some(match place {
                    Some(id) => self.decl(&id),
                    None => format!("{}#Startup", self.module_tag(key)),
                })
            } else {
                None
            }
        } else {
            None
        };
        let mut suffix = String::new();
        if !steps.is_empty() {
            suffix = self.steps_text(steps);
        }
        let identity = Identity(module.key.clone(), node);
        let sort = (module.syntax.nodes[node].span.start(), node);
        self.token(Some(identity), sort, base, owner, suffix)
    }

    fn place_owner(module: &loader::Module, node: usize) -> Option<DeclarationId> {
        let span = &module.syntax.nodes[node].span;
        module
            .declarations
            .iter()
            .filter(|d| {
                matches!(
                    d.id.kind,
                    DeclarationKind::Function
                        | DeclarationKind::Implementation
                        | DeclarationKind::Expectation
                ) && d.span.start() <= span.start()
                    && span.end() <= d.span.end()
            })
            .min_by_key(|d| d.span.end() - d.span.start())
            .map(|d| d.id.clone())
    }

    fn projection(&mut self, projection: Projection<'g>) -> String {
        match projection {
            Projection::Field(field) => {
                format!(
                    ".{}",
                    field.name.as_deref().expect("a projected field has a name")
                )
            }
            Projection::TupleElement(element) => format!(".{element}"),
            Projection::VariantPayload { variant, index } => {
                format!(".{}[{}]", self.decl(variant), index)
            }
        }
    }

    fn steps_text(&mut self, steps: &[Projection<'g>]) -> String {
        let mut text = String::new();
        for step in steps {
            text.push_str(&self.projection(*step));
        }
        text
    }

    fn finding_function(&self, finding: &Finding<'_>) -> String {
        let module = self.module(finding.site.module);
        match Self::place_owner(module, finding.site.node) {
            Some(id) => self.decl(&id),
            None => format!("{}#Startup", self.module_tag(finding.site.module)),
        }
    }

    fn rejected_without_mir(&mut self, root: &RootReport<'g>) {
        let report = self.report;
        let site = root.site();
        let root_owner = match root.owner() {
            BodyOwner::Startup => None,
            BodyOwner::Declaration(id) => Some((*id).clone()),
        };
        let findings: Vec<&Finding<'g>> = report
            .findings()
            .iter()
            .filter(|finding| {
                finding.site.module == site.module
                    && Self::place_owner(self.module(finding.site.module), finding.site.node)
                        == root_owner
            })
            .collect();
        let mut printed = !findings.is_empty();
        for finding in findings {
            let line = print_finding(self.graph, report, finding);
            self.push(0, line);
        }
        let mut seen: BTreeSet<String> = BTreeSet::new();
        for dependency in root.dependencies() {
            let bodies = if dependency.contract == DependencyContract::ActiveDisposer {
                report.active_disposers()
            } else if dependency.contract == DependencyContract::OrdinaryCall {
                report.roots()
            } else {
                continue;
            };
            let target = bodies.iter().find(|other| {
                matches!(
                    other.owner(),
                    BodyOwner::Declaration(id) if id == dependency.declaration
                )
            });
            let Some(target) = target else { continue };
            if std::ptr::eq(target, root)
                || target.ordinary_completion() != Completion::SourceRejected
            {
                continue;
            }
            let disposer = report
                .active_disposers()
                .iter()
                .any(|other| std::ptr::eq(other, target));
            let name = self.root_name(target, disposer);
            if seen.insert(name.clone()) {
                let line = format!("rejected through {name}");
                self.push(0, line);
                printed = true;
            }
        }
        if !printed {
            let disposer = report
                .active_disposers()
                .iter()
                .any(|other| std::ptr::eq(other, root));
            panic!(
                "a rejected root without MIR holds neither a finding nor a rejected dependency: {}",
                self.root_name(root, disposer)
            );
        }
    }

    fn finish(self) -> String {
        let mut groups: BTreeMap<(String, Option<String>), Vec<usize>> = BTreeMap::new();
        for (index, token) in self.tokens.iter().enumerate() {
            groups
                .entry((token.base.clone(), token.owner.clone()))
                .or_default()
                .push(index);
        }
        let mut resolved: Vec<Option<String>> = vec![None; self.tokens.len()];
        for ((base, _owner), members) in groups {
            let mut identities: Vec<(Identity, (usize, usize))> = Vec::new();
            for &index in &members {
                let token = &self.tokens[index];
                if let Some(identity) = &token.identity
                    && !identities.iter().any(|(known, _)| known == identity)
                {
                    identities.push((identity.clone(), token.sort));
                }
            }
            if identities.len() < 2 {
                continue;
            }
            identities.sort_by_key(|(_, sort)| *sort);
            for (rank, (identity, _)) in identities.iter().enumerate() {
                let name = if rank == 0 {
                    base.clone()
                } else {
                    format!("{base}#{}", rank + 1)
                };
                for &index in members
                    .iter()
                    .filter(|index| self.tokens[**index].identity.as_ref() == Some(identity))
                {
                    resolved[index] = Some(name.clone());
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
                let index: usize = after[..end].parse().expect("a text token index");
                let token = &self.tokens[index];
                out.push_str(resolved[index].as_deref().unwrap_or(&token.base));
                out.push_str(&token.suffix);
                if let Some(owner) = &token.owner {
                    out.push_str(&format!(" of {owner}"));
                }
                rest = &after[end + TOKEN.len_utf8()..];
            }
            out.push_str(rest);
            out.push('\n');
        }
        out
    }
}

#[derive(Clone, Default)]
struct Section {
    own: Option<String>,
    section: String,
}
impl<'g, 'a> Printer<'g, 'a> {
    fn root(&mut self, root: &RootReport<'g>) {
        let RootReport {
            unresolved: _,
            site,
            owner,
            ordinary_completion,
            blocked_at,
            own_blocked: _,
            ordinary_mir,
            enabled_frame,
            selected_call,
            forwarded_call,
            replacement,
            dependencies,
        } = root;
        let disposer = self
            .report
            .active_disposers()
            .iter()
            .any(|other| std::ptr::eq(other, root));
        let name = self.root_name(root, disposer);
        let completion = root.completion();
        let mut heading = format!("{name} {}", self.completion_word(completion));
        if *ordinary_completion != completion {
            heading.push_str(&format!(
                " (ordinary {})",
                self.completion_word(*ordinary_completion)
            ));
        }
        if let Some(site) = blocked_at {
            heading.push_str(&format!(", blocked at {}", self.site(*site)));
        }
        self.push(0, heading);
        self.home = Some((
            site.module.clone(),
            match owner {
                BodyOwner::Startup => None,
                BodyOwner::Declaration(id) => Some((*id).clone()),
            },
        ));
        if root.completion() == Completion::SourceRejected
            && root.mir().is_none()
            && root.ordinary_mir().is_none()
        {
            self.rejected_without_mir(root);
        }
        let mut annotations: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        let mut extra_successors: BTreeMap<usize, &CancellationSuccessor<'g>> = BTreeMap::new();
        if let Delivery::Proved(cancellation) = enabled_frame {
            let Cancellation {
                entry_site: _,
                on_entry_delivery: _,
                successors,
            } = cancellation;
            for (block, successor) in successors {
                extra_successors.insert(*block, successor);
            }
        }
        if let Delivery::Proved(call) = selected_call {
            let GraphRetainingCall {
                call: call_site,
                caller_entry_site: _,
                on_caller_entry_delivery: _,
                suspended: _,
            } = call.as_ref();
            annotations
                .entry(call_site.block)
                .or_default()
                .push(format!(
                    "selected call here at {} callee {}",
                    self.site(call_site.site),
                    self.root_at(call_site.callee_root)
                ));
        }
        if let Delivery::Proved(call) = forwarded_call {
            let GraphForwardedRetainingCall {
                call: call_site,
                caller_entry_site: _,
                on_caller_entry_delivery: _,
                leaf_checkpoint: _,
                suspended: _,
            } = call.as_ref();
            annotations
                .entry(call_site.block)
                .or_default()
                .push(format!(
                    "forwarded call here at {} callee {}",
                    self.site(call_site.site),
                    self.root_at(call_site.callee_root)
                ));
        }
        if let Delivery::Proved(interval) = replacement {
            let ReplacementCancellation {
                displacement,
                installation,
                staged: _,
                installed: _,
                implementation: _,
                deferred: _,
                callee: _,
                entry: _,
                post_install_call,
                ordinary_suffix,
                installed_cleanup: _,
            } = interval.as_ref();
            for (block, role) in [
                (*displacement, "displacement"),
                (*installation, "installation"),
                (*post_install_call, "post install call"),
                (*ordinary_suffix, "ordinary suffix"),
            ] {
                annotations
                    .entry(block)
                    .or_default()
                    .push(format!("replacement {role} here"));
            }
        }
        if let Delivery::Rejected {
            finding_id: _,
            via_call,
        } = enabled_frame
            && let Some(call) = via_call
        {
            annotations.entry(call.block).or_default().push(format!(
                "enabled frame rejected via call at {} callee {}",
                self.site(call.site),
                self.root_at(call.callee_root)
            ));
        }
        if let Delivery::Rejected {
            finding_id: _,
            via_call,
        } = selected_call
            && let Some(call) = via_call
        {
            annotations.entry(call.block).or_default().push(format!(
                "selected call rejected via call at {} callee {}",
                self.site(call.site),
                self.root_at(call.callee_root)
            ));
        }
        if let Delivery::Rejected {
            finding_id: _,
            via_call,
        } = forwarded_call
            && let Some(call) = via_call
        {
            annotations.entry(call.block).or_default().push(format!(
                "forwarded call rejected via call at {} callee {}",
                self.site(call.site),
                self.root_at(call.callee_root)
            ));
        }
        if let Delivery::Rejected {
            finding_id: _,
            via_call,
        } = replacement
            && let Some(call) = via_call
        {
            annotations.entry(call.block).or_default().push(format!(
                "replacement rejected via call at {} callee {}",
                self.site(call.site),
                self.root_at(call.callee_root)
            ));
        }
        if let Some(mir) = ordinary_mir {
            self.mir(mir, 0, &annotations, &extra_successors);
        }
        self.delivery_frame(enabled_frame);
        self.delivery_call("selected call", selected_call);
        self.delivery_forwarded(forwarded_call);
        self.delivery_replacement(replacement);
        for dependency in dependencies {
            self.dependency(dependency);
        }
    }

    fn root_at(&self, index: usize) -> String {
        let roots = self.report.roots();
        let root = roots.get(index).expect("a root of this report");
        let disposer = self
            .report
            .active_disposers()
            .iter()
            .any(|other| std::ptr::eq(other, root));
        let name = match root.owner() {
            BodyOwner::Startup => format!("{}#Startup", self.module_tag(root.site().module)),
            BodyOwner::Declaration(id) => format!(
                "{}#{}",
                self.module_tag(&id.module),
                self.declaration_name(&id.module, id)
            ),
        };
        if disposer {
            format!("disposer {name}")
        } else {
            name
        }
    }

    fn completion_word(&self, completion: Completion) -> &'static str {
        match completion {
            Completion::Checked => "Checked",
            Completion::SourceRejected => "SourceRejected",
            Completion::Incomplete => "Incomplete",
        }
    }

    fn labels_of(mir: &Mir<'g>) -> Vec<Section> {
        let count = mir.blocks.len();
        let mut predecessors: Vec<Vec<(usize, bool)>> = vec![Vec::new(); count];
        for (index, block) in mir.blocks.iter().enumerate() {
            let Block {
                site: _,
                operation: _,
                terminator,
                fresh_result_storage: _,
            } = block;
            match terminator {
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

    fn block_ref(&self, block: usize) -> String {
        self.labels
            .get(block)
            .expect("a block index in the MIR")
            .section
            .clone()
    }

    fn mir(
        &mut self,
        mir: &Mir<'g>,
        indent: usize,
        annotations: &BTreeMap<usize, Vec<String>>,
        extra_successors: &BTreeMap<usize, &CancellationSuccessor<'g>>,
    ) {
        let saved = std::mem::take(&mut self.labels);
        self.labels = Self::labels_of(mir);
        let Mir {
            entry,
            blocks,
            slot_types: _,
            disposer_bodies,
            cancellation,
            replacement,
            active_leaf,
        } = mir;
        for (index, block) in blocks.iter().enumerate() {
            let Block {
                site: _,
                operation,
                terminator,
                fresh_result_storage,
            } = block;
            if let Some(label) = &self.labels[index].own {
                let mut line = label.clone();
                if index == *entry {
                    line.push_str(" (entry)");
                }
                self.push(indent, line);
            }
            self.operation(operation, indent + 2);
            let goto_to_joined = matches!(terminator, Terminator::Goto(target)
                if self.labels.get(*target).is_some_and(|section| section.own.is_none()));
            if !goto_to_joined {
                self.terminator(terminator, indent + 2);
            }
            if fresh_result_storage.is_some() {
                self.push(indent + 2, "fresh result storage".to_string());
            }
            if cancellation
                .as_ref()
                .is_some_and(|proof| proof.successor(index).is_some())
                || extra_successors.contains_key(&index)
            {
                self.push(indent + 2, "delivery at this block:".to_string());
            }
            if let Some(cancellation) = cancellation
                && let Some(successor) = cancellation.successor(index)
            {
                self.cancellation_successor(successor, indent + 4);
            }
            if let Some(successor) = extra_successors.get(&index) {
                self.cancellation_successor(successor, indent + 4);
            }
            if let Some(extra) = annotations.get(&index) {
                for line in extra {
                    self.push(indent + 2, line.clone());
                }
            }
        }
        for (node, ty) in mir.slot_types() {
            if let Some(first) = blocks.first() {
                let text = self.place(first.site.module, node, &[]);
                let line = format!("slot {text} : {}", self.type_text(ty));
                self.push(indent, line);
            }
        }
        for (id, body) in disposer_bodies.iter() {
            let line = format!("disposer body {}", self.decl(id));
            self.push(indent, line);
            self.mir(body, indent + 2, &BTreeMap::new(), &BTreeMap::new());
        }
        if let Some(cancellation) = cancellation {
            self.cancellation_facts(cancellation, indent);
        }
        if let Some(replacement) = replacement {
            self.replacement_interval(replacement, indent);
        }
        if let Some(leaf) = active_leaf {
            let line = format!("active leaf {}", self.decl(leaf));
            self.push(indent, line);
        }
        self.labels = saved;
    }

    fn cancellation_facts(&mut self, proof: &Cancellation<'g>, indent: usize) {
        let Cancellation {
            entry_site,
            on_entry_delivery,
            successors: _,
        } = proof;
        let line = format!("cancellation entry at {}", self.site(*entry_site));
        self.push(indent, line);
        self.cancellation_exit("entry delivery", on_entry_delivery, indent);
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
                let line = format!(
                    "callee {} entry at {}",
                    self.decl(callee),
                    self.site(*entry)
                );
                self.push(indent, line);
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
        let RetainingCallCancellation {
            callee,
            arguments,
            body,
            destination,
            possible_backing,
            caller_cleanup,
        } = call;
        let line = format!("retaining call callee={}", self.decl(callee));
        self.push(indent, line);
        for argument in arguments {
            let CancellationArgument { staged, parameter } = argument;
            let line = format!(
                "argument staged={} parameter={}",
                self.place_ref(staged),
                self.place_ref(parameter)
            );
            self.push(indent + 2, line);
        }
        self.push(indent + 2, "body:".to_string());
        self.mir(body, indent + 4, &BTreeMap::new(), &BTreeMap::new());
        let line = format!("destination={}", self.place_ref(destination));
        self.push(indent + 2, line);
        for backing in possible_backing {
            let line = format!("possible backing {}", self.place_ref(backing));
            self.push(indent + 2, line);
        }
        if !caller_cleanup.is_empty() {
            self.push(indent + 2, "caller cleanup:".to_string());
            for item in caller_cleanup {
                let text = self.cleanup_text(item);
                self.push(indent + 4, text);
            }
        }
    }

    fn forwarded_retaining_call_cancellation(
        &mut self,
        call: &ForwardedRetainingCallCancellation<'g>,
        indent: usize,
    ) {
        let ForwardedRetainingCallCancellation {
            callee,
            body,
            leaf_checkpoint,
            suspended,
        } = call;
        let line = format!(
            "forwarded retaining call callee={} leaf checkpoint at {}",
            self.decl(callee),
            self.site(*leaf_checkpoint)
        );
        self.push(indent, line);
        self.push(indent + 2, "body:".to_string());
        self.mir(body, indent + 4, &BTreeMap::new(), &BTreeMap::new());
        let SuspendedForwardingFrame {
            argument,
            caller_cleanup,
        } = suspended;
        let CancellationArgument { staged, parameter } = argument;
        let line = format!(
            "argument staged={} parameter={}",
            self.place_ref(staged),
            self.place_ref(parameter)
        );
        self.push(indent + 2, line);
        if !caller_cleanup.is_empty() {
            self.push(indent + 2, "caller cleanup:".to_string());
            for item in caller_cleanup {
                let text = self.cleanup_text(item);
                self.push(indent + 4, text);
            }
        }
    }

    fn cancellation_exit(&mut self, label: &str, exit: &CancellationExit<'g>, indent: usize) {
        let CancellationExit { retained, cleanup } = exit;
        match retained {
            None => {
                let line = format!("{label} retains nothing");
                self.push(indent, line);
            }
            Some(retained) => {
                let RetainedAtDelivery {
                    parameter,
                    last_store,
                } = retained;
                let last = match last_store {
                    Some(site) => self.site(*site),
                    None => "none".to_string(),
                };
                let line = format!(
                    "{label} retains {} last store {last}",
                    self.place_ref(parameter)
                );
                self.push(indent, line);
            }
        }
        if cleanup.is_empty() {
            let line = format!("{label} cleans nothing");
            self.push(indent, line);
        } else {
            for item in cleanup {
                let text = self.cleanup_text(item);
                self.push(indent, text);
            }
        }
    }

    fn replacement_interval(&mut self, interval: &ReplacementCancellation<'g>, indent: usize) {
        let ReplacementCancellation {
            displacement: _,
            installation: _,
            staged,
            installed,
            implementation,
            deferred,
            callee,
            entry,
            post_install_call: _,
            ordinary_suffix: _,
            installed_cleanup,
        } = interval;
        let line = format!(
            "replacement implementation={} callee={} entry at {}",
            self.decl(implementation),
            self.decl(callee),
            self.site(*entry)
        );
        self.push(indent, line);
        let staged_text = self.place_ref(staged);
        let installed_text = self.place_ref(installed);
        let line = format!("staged={staged_text} installed={installed_text}");
        self.push(indent + 2, line);
        let DeferredDisposerCheckpoint {
            call,
            resume,
            defer_fields,
            operand,
            remainder,
        } = deferred;
        let disposer_mir = self.disposer_mir(implementation);
        let disposer_labels = Self::labels_of(disposer_mir);
        let operand_text = self.place_ref(operand);
        let remainder_text = self.place_ref(remainder);
        let call_text = self.deferred_block_ref(&disposer_labels, disposer_mir, *call);
        let resume_text = self.deferred_block_ref(&disposer_labels, disposer_mir, *resume);
        let defer_fields_text =
            self.deferred_block_ref(&disposer_labels, disposer_mir, *defer_fields);
        let line = format!(
            "deferred call={call_text} resume={resume_text} defer fields={defer_fields_text} operand={operand_text} remainder={remainder_text}",
        );
        self.push(indent + 2, line);
        if !installed_cleanup.is_empty() {
            self.push(indent + 2, "installed cleanup:".to_string());
            for item in installed_cleanup {
                let text = self.cleanup_text(item);
                self.push(indent + 4, text);
            }
        }
    }

    fn disposer_mir(&self, implementation: &DeclarationId) -> &'a Mir<'g> {
        let root = self
            .report
            .active_disposers()
            .iter()
            .find(|root| matches!(root.owner(), BodyOwner::Declaration(id) if id == implementation))
            .expect("a replacement has an active disposer");
        root.ordinary_mir()
            .expect("the active disposer has ordinary MIR")
    }

    fn block_operation_summary(&self, mir: &Mir<'g>, block: usize) -> String {
        let b = mir
            .blocks
            .get(block)
            .expect("a block of the checked active disposer MIR");
        let mut sub = Printer::new(self.graph, self.report);
        sub.home = self.home.clone();
        sub.operation(&b.operation, 0);
        sub.finish()
            .lines()
            .next()
            .expect("the printer prints an operation")
            .to_string()
    }

    fn deferred_block_ref(&self, labels: &[Section], mir: &Mir<'g>, block: usize) -> String {
        let label = labels
            .get(block)
            .expect("a block of the checked active disposer MIR")
            .section
            .clone();
        let op_summary = self.block_operation_summary(mir, block);
        format!("{label} {op_summary}")
    }
}

impl<'g, 'a> Printer<'g, 'a> {
    fn option_place(&mut self, place: &Option<Place<'g>>) -> String {
        match place {
            Some(place) => self.place_ref(place),
            None => "None".to_string(),
        }
    }

    fn place_ref(&mut self, place: &Place<'g>) -> String {
        self.place(place.root.module, place.root.node, place.path.steps())
    }

    fn operation(&mut self, operation: &Operation<'g>, indent: usize) {
        match operation {
            Operation::None => self.push(indent, "None".to_string()),
            Operation::Initialize(place) => {
                let text = self.place_ref(place);
                let line = format!("Initialize {text}");
                self.push(indent, line);
            }
            Operation::Copy { from, into } => {
                let (from_text, into_text) = (self.place_ref(from), self.option_place(into));
                let line = format!("Copy from={from_text} into={into_text}");
                self.push(indent, line);
            }
            Operation::Move { from, into } => {
                let (from_text, into_text) = (self.place_ref(from), self.option_place(into));
                let line = format!("Move from={from_text} into={into_text}");
                self.push(indent, line);
            }
            Operation::CommitListText {
                elements,
                into,
                backing,
                provider,
            } => {
                let places: Vec<String> = elements.iter().map(|p| self.place_ref(p)).collect();
                let line = format!(
                    "CommitListText elements=[{}] into={} backing={} provider={}",
                    places.join(", "),
                    self.place_ref(into),
                    self.collection_repr(backing),
                    provider.link()
                );
                self.push(indent, line);
            }
            Operation::CommitListRecordText {
                elements,
                into,
                backing,
                provider,
            } => {
                let places: Vec<String> = elements.iter().map(|p| self.place_ref(p)).collect();
                let line = format!(
                    "CommitListRecordText elements=[{}] into={} backing={} provider={}",
                    places.join(", "),
                    self.place_ref(into),
                    self.collection_repr(backing),
                    provider.link()
                );
                self.push(indent, line);
            }
            Operation::CommitListI32 {
                elements,
                into,
                backing,
                provider,
            } => {
                let places: Vec<String> = elements.iter().map(|p| self.place_ref(p)).collect();
                let line = format!(
                    "CommitListI32 elements=[{}] into={} backing={} provider={}",
                    places.join(", "),
                    self.place_ref(into),
                    self.collection_repr(backing),
                    provider.link()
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
                    self.place_ref(source),
                    self.place_ref(cursor),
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
                    self.place_ref(cursor),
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
                    self.place_ref(source),
                    self.place_ref(cursor),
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
                    self.place_ref(cursor),
                    self.place_ref(into),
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
                    self.place_ref(source),
                    self.place_ref(cursor),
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
                    self.place_ref(cursor),
                    self.place_ref(into),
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
                    self.place_ref(source),
                    self.place_ref(cursor),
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
                    self.place_ref(cursor),
                    self.place_ref(into),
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
                    self.place_ref(source),
                    self.place_ref(holder)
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
                    self.place_ref(parent),
                    self.place_ref(holder)
                );
                self.push(indent, line);
            }
            Operation::Dereference { from, path, into } => {
                let (from_text, into_text) = (self.place_ref(from), self.option_place(into));
                let steps = self.steps_text(path.steps());
                let line = format!("Dereference from={from_text} path={steps} into={into_text}");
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
                    self.place_ref(view),
                    self.place_ref(backing),
                    self.option_place(into),
                    self.decl(owner),
                    representation.link(),
                    provider.link()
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
                    self.place_ref(list),
                    self.element_index(index),
                    self.place_ref(into),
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
                    self.place_ref(from),
                    self.place_ref(into)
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
                    self.place_ref(left),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Mul { left, right, into } => {
                let line = format!(
                    "CheckedI32Mul left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Add { left, right, into } => {
                let line = format!(
                    "CheckedI32Add left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Sub { left, right, into } => {
                let line = format!(
                    "CheckedI32Sub left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Div { left, right, into } => {
                let line = format!(
                    "CheckedI32Div left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::CheckedI32Rem { left, right, into } => {
                let line = format!(
                    "CheckedI32Rem left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::NegateI32 { operand, into } => {
                let line = format!(
                    "NegateI32 operand={} into={}",
                    self.place_ref(operand),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::NotBool { operand, into } => {
                let line = format!(
                    "NotBool operand={} into={}",
                    self.place_ref(operand),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::EqualI32 { left, right, into } => {
                let line = format!(
                    "EqualI32 left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::NotEqualI32 { left, right, into } => {
                let line = format!(
                    "NotEqualI32 left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::LessI32 { left, right, into } => {
                let line = format!(
                    "LessI32 left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::LessEqI32 { left, right, into } => {
                let line = format!(
                    "LessEqI32 left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::GreaterI32 { left, right, into } => {
                let line = format!(
                    "GreaterI32 left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::GreaterEqI32 { left, right, into } => {
                let line = format!(
                    "GreaterEqI32 left={} right={} into={}",
                    self.place_ref(left),
                    self.place_ref(right),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::FormatI32Template { holes, into } => {
                let places: Vec<String> = holes.iter().map(|p| self.place_ref(p)).collect();
                let line = format!(
                    "FormatI32Template holes=[{}] into={}",
                    places.join(", "),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::BorrowStatic { holder, literal } => {
                let line = format!(
                    "BorrowStatic holder={} literal={}",
                    self.place_ref(holder),
                    self.site(*literal)
                );
                self.push(indent, line);
            }
            Operation::CopyReferent { from, into } => {
                let line = format!(
                    "CopyReferent from={} into={}",
                    self.place_ref(from),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::BindBorrowedMember {
                descriptor,
                projection,
                into,
                binding,
            } => {
                let projection_text = self.steps_text(projection.steps());
                let line = format!(
                    "BindBorrowedMember descriptor={} projection={projection_text} into={} binding={binding:?}",
                    self.place_ref(descriptor),
                    self.place_ref(into)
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
                    self.place_ref(environment),
                    self.option_place(capture)
                );
                self.push(indent, line);
            }
            Operation::StageScopedValue { from, retirement } => {
                let retirement_text = self.cleanup_text(retirement);
                let line = format!(
                    "StageScopedValue from={} retirement={retirement_text}",
                    self.place_ref(from)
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
                    self.place_ref(from),
                    self.place_ref(into),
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
                let places: Vec<String> = arguments.iter().map(|p| self.place_ref(p)).collect();
                let line = format!(
                    "Call callee={} arguments=[{}] into={}",
                    self.decl(callee),
                    places.join(", "),
                    self.option_place(into)
                );
                self.push(indent, line);
            }
            Operation::WriteLine { text } => {
                let line = format!("WriteLine text={}", self.place_ref(text));
                self.push(indent, line);
            }
            Operation::Panic { message } => {
                let line = format!("Panic message={}", self.place_ref(message));
                self.push(indent, line);
            }
            Operation::AppendText { target, text } => {
                let line = format!(
                    "AppendText target={} text={}",
                    self.place_ref(target),
                    self.place_ref(text)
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
                    self.place_ref(argument),
                    self.place_ref(into),
                    self.callable_layout(layout)
                );
                self.push(indent, line);
                self.push(indent + 2, "body:".to_string());
                self.mir(body, indent + 4, &BTreeMap::new(), &BTreeMap::new());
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
                    let line = format!("slot {index}:");
                    self.push(indent + 2, line);
                    self.list_arrow_frame(frame, indent + 4);
                }
            }
            Operation::ScopedJoin(proof) => {
                let ScopedJoinProof {
                    family,
                    implementation,
                    bridge,
                    frames,
                    entries,
                    waiting,
                    before_commit,
                    parent_exit,
                } = proof.as_ref();
                let line = format!(
                    "ScopedJoin family={} implementation={} bridge={}",
                    self.decl(family),
                    self.decl(implementation),
                    self.decl(bridge)
                );
                self.push(indent, line);
                for (index, frame) in frames.iter().enumerate() {
                    let line = format!("frame {index}:");
                    self.push(indent + 2, line);
                    self.scoped_join_frame(frame, indent + 4);
                }
                let hoisted = join_constant_lists(waiting);
                let hoisted_flags = [
                    hoisted.retained_backings.is_some(),
                    hoisted.environment_backings.is_some(),
                    hoisted.exclusive_backings.is_some(),
                    hoisted.retained_results.is_some(),
                ];
                let state_names: Vec<String> = waiting
                    .iter()
                    .map(|wait| self.compact_state_name(wait, &hoisted_flags))
                    .collect();
                for (word, list) in [
                    ("retained backings", &hoisted.retained_backings),
                    ("environment backings", &hoisted.environment_backings),
                    ("exclusive backings", &hoisted.exclusive_backings),
                    ("retained results", &hoisted.retained_results),
                ] {
                    if let Some(list) = list {
                        let places: Vec<String> =
                            list.iter().map(|p| self.option_place(p)).collect();
                        let line = format!("{word}=[{}]", places.join(","));
                        self.push(indent + 2, line);
                    }
                }
                self.join_entries(entries, &state_names, indent + 2);
                for (index, wait) in waiting.iter().enumerate() {
                    self.join_wait(wait, &state_names, index, indent + 2);
                }
                if !before_commit.is_empty() {
                    self.push(indent + 2, "before commit:".to_string());
                    for item in before_commit {
                        let text = self.cleanup_text(item);
                        self.push(indent + 4, text);
                    }
                }
                self.push(indent + 2, "parent exit:".to_string());
                self.cancellation_exit("exit", parent_exit, indent + 4);
            }
            Operation::CallScalarCopy {
                implementation,
                argument,
                into,
            } => {
                let line = format!(
                    "CallScalarCopy implementation={} argument={} into={}",
                    self.decl(implementation),
                    self.place_ref(argument),
                    self.option_place(into)
                );
                self.push(indent, line);
            }
            Operation::DisposeText { operand, element } => {
                let line = format!(
                    "DisposeText operand={} element={}",
                    self.place_ref(operand),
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
                    self.place_ref(operand)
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
                    self.place_ref(argument),
                    self.place_ref(into)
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
                    self.place_ref(argument),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::CallIntoTemporary {
                callee,
                arguments,
                into,
            } => {
                let places: Vec<String> = arguments.iter().map(|p| self.place_ref(p)).collect();
                let line = format!(
                    "CallIntoTemporary callee={} arguments=[{}] into={}",
                    self.decl(callee),
                    places.join(", "),
                    self.place_ref(into)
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
                    self.place_ref(receiver),
                    self.site(*origin),
                    self.place_ref(into)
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
                    self.place_ref(argument),
                    self.site(*origin),
                    self.place_ref(into)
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
                    self.place_ref(argument),
                    self.place_ref(receiver),
                    self.site(*origin),
                    self.place_ref(into)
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
                    self.place_ref(receiver),
                    self.site(*origin),
                    self.place_ref(into)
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
                    self.place_ref(receiver),
                    self.site(*origin),
                    self.site(*field),
                    self.place_ref(into)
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
                    self.place_ref(input)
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
                let places: Vec<String> = inputs.iter().map(|p| self.place_ref(p)).collect();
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
                let places: Vec<String> = arguments.iter().map(|p| self.place_ref(p)).collect();
                let line = format!(
                    "CallRetainingWithBool callee={} destination={} arguments=[{}] input={} second input={}",
                    self.decl(callee),
                    self.retained_place(destination),
                    places.join(", "),
                    self.place_ref(input),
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
                let places: Vec<String> = arguments.iter().map(|p| self.place_ref(p)).collect();
                let line = format!(
                    "CallRetainingWithOptionBool callee={} destination={} arguments=[{}] into={}",
                    self.decl(callee),
                    self.retained_place(destination),
                    places.join(", "),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::TestVariant {
                operand,
                path,
                success,
            } => {
                let member = if path.is_root() {
                    String::new()
                } else {
                    format!(" path={}", self.steps_text(path.steps()))
                };
                let line = format!(
                    "TestVariant operand={}{member} success={}",
                    self.place_ref(operand),
                    self.decl(success)
                );
                self.push(indent, line);
            }
            Operation::CopyOptionPayload { operand, into } => {
                let line = format!(
                    "CopyOptionPayload operand={} into={}",
                    self.place_ref(operand),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::TakeOptionPayload { operand, into } => {
                let line = format!(
                    "TakeOptionPayload operand={} into={}",
                    self.place_ref(operand),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::TakeVariantPayload {
                operand,
                variant,
                into,
                release,
            } => {
                let targets: Vec<String> = into
                    .iter()
                    .map(|(index, place)| format!("{index}={}", self.place_ref(place)))
                    .collect();
                let line = format!(
                    "TakeVariantPayload operand={} variant={} into=[{}] release=[{}]",
                    self.place_ref(operand),
                    self.decl(variant),
                    targets.join(","),
                    release
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                );
                self.push(indent, line);
            }
            Operation::EndEmptyOption(place) => {
                let text = self.place_ref(place);
                let line = format!("EndEmptyOption {text}");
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
                    self.place_ref(into)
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
                    self.place_ref(payload),
                    self.place_ref(into)
                );
                self.push(indent, line);
            }
            Operation::TakeResultSuccess { operand, into } => {
                let line = format!(
                    "TakeResultSuccess operand={} into={}",
                    self.place_ref(operand),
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
                    self.place_ref(operand),
                    self.place_ref(into),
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
                    self.place_ref(operand),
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
                let module = self.module(operand.root.module);
                let origin_text = self.token_source(module, origin);
                let line = format!(
                    "WrapResultFailure operand={} payload={} into={} variant={} wrapper={} origin={origin_text} cause display={}",
                    self.place_ref(operand),
                    self.place_ref(payload),
                    self.place_ref(into),
                    self.decl(variant),
                    self.decl(wrapper),
                    self.decl(cause_display)
                );
                self.push(indent, line);
            }
            Operation::Dispose { callee, operand } => {
                let line = format!(
                    "Dispose callee={} operand={}",
                    self.decl(callee),
                    self.place_ref(operand)
                );
                self.push(indent, line);
            }
            Operation::EndDescriptor { operand } => {
                let line = format!("EndDescriptor operand={}", self.place_ref(operand));
                self.push(indent, line);
            }
            Operation::Install { target, incoming } => {
                let line = format!(
                    "Install target={} incoming={}",
                    self.place_ref(target),
                    self.place_ref(incoming)
                );
                self.push(indent, line);
            }
            Operation::CopyThrough { descriptor, into } => {
                let line = format!(
                    "CopyThrough descriptor={} into={}",
                    self.place_ref(descriptor),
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
                    self.place_ref(descriptor),
                    self.place_ref(incoming)
                );
                self.push(indent, line);
            }
            Operation::InstallThroughTwoHop {
                parameter,
                incoming,
            } => {
                let line = format!(
                    "InstallThroughTwoHop parameter={} incoming={}",
                    self.place_ref(parameter),
                    self.place_ref(incoming)
                );
                self.push(indent, line);
            }
            Operation::Export(place) => {
                let text = self.place_ref(place);
                let line = format!("Export {text}");
                self.push(indent, line);
            }
            Operation::Drop(place) => {
                let text = self.place_ref(place);
                let line = format!("Drop {text}");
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
                    for item in cleanups {
                        let text = self.cleanup_text(item);
                        self.push(indent + 2, text);
                    }
                }
            }
        }
    }

    fn terminator(&mut self, terminator: &Terminator<'g>, indent: usize) {
        let line = match terminator {
            Terminator::Goto(target) => format!("Goto {}", self.block_ref(*target)),
            Terminator::Branch { yes, no } => {
                format!(
                    "Branch yes={} no={}",
                    self.block_ref(*yes),
                    self.block_ref(*no)
                )
            }
            Terminator::BranchOn { test, yes, no } => format!(
                "BranchOn test={} yes={} no={}",
                self.place_ref(test),
                self.block_ref(*yes),
                self.block_ref(*no)
            ),
            Terminator::Return => "Return".to_string(),
            Terminator::FinishStartup => "FinishStartup".to_string(),
            Terminator::FinishExpectation => "FinishExpectation".to_string(),
        };
        self.push(indent, line);
    }

    fn cleanup_text(&mut self, cleanup: &Cleanup<'g>) -> String {
        match cleanup {
            Cleanup::EndStorage(place) => format!("EndStorage {}", self.place_ref(place)),
            Cleanup::Drop(place) => format!("Drop {}", self.place_ref(place)),
            Cleanup::DropFreshResultError {
                operand,
                origin,
                variant,
                wrapper,
                storage_source: _,
            } => format!(
                "DropFreshResultError operand={} origin={} variant={} wrapper={}",
                self.place_ref(operand),
                self.site(*origin),
                self.decl(variant),
                self.decl(wrapper)
            ),
            Cleanup::DropOptionPayload { operand, some } => format!(
                "DropOptionPayload operand={} some={}",
                self.place_ref(operand),
                self.decl(some)
            ),
            Cleanup::DropCapture { closure, field } => format!(
                "DropCapture closure={} field={}",
                self.site(*closure),
                self.site(*field)
            ),
            Cleanup::ConsumeCallableTransfer { operand, layout } => format!(
                "ConsumeCallableTransfer operand={} layout={}",
                self.place_ref(operand),
                self.callable_layout(layout)
            ),
            Cleanup::InvokeDisposer {
                operand,
                implementation,
            } => format!(
                "InvokeDisposer operand={} implementation={}",
                self.place_ref(operand),
                self.decl(implementation)
            ),
            Cleanup::ReleaseGuard {
                operand,
                implementation,
                entry,
            } => format!(
                "ReleaseGuard operand={} implementation={} entry={}",
                self.place_ref(operand),
                self.decl(implementation),
                self.decl(entry)
            ),
            Cleanup::DisposeListI32 {
                operand,
                implementation,
                bridge,
            } => format!(
                "DisposeListI32 operand={} implementation={} bridge={}",
                self.place_ref(operand),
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
                self.place_ref(operand),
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
                self.place_ref(cursor),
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
                self.place_ref(operand),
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
                self.place_ref(cursor),
                self.decl(implementation),
                self.decl(bridge),
                self.text_element_disposal(element)
            ),
            Cleanup::DropYieldedOptionText { operand, element } => format!(
                "DropYieldedOptionText operand={} element={}",
                self.place_ref(operand),
                self.option_text_disposal(element)
            ),
            Cleanup::DisposeListOptionText {
                operand,
                implementation,
                bridge,
                element,
            } => format!(
                "DisposeListOptionText operand={} implementation={} bridge={} element={}",
                self.place_ref(operand),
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
                self.place_ref(cursor),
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
                self.place_ref(cursor),
                self.decl(implementation),
                self.decl(bridge),
                self.record_text_disposal(element)
            ),
            Cleanup::DeferDisposerFields { from, into } => format!(
                "DeferDisposerFields from={} into={}",
                self.place_ref(from),
                self.place_ref(into)
            ),
        }
    }

    fn element_disposal(&self, element: &ElementDisposal<'g>) -> String {
        match element {
            ElementDisposal::Owner(owner) => {
                format!("Owner({})", self.decl(owner))
            }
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
                self.site_text_static(*field),
                self.decl(implementation)
            ),
            CaptureCopyEffect::Text {
                field,
                copy,
                dispose,
            } => format!(
                "Text {{ field={} copy={copy:?} dispose={dispose:?} }}",
                self.site_text_static(*field)
            ),
        }
    }

    fn site_text_static(&self, site: Site<'g>) -> String {
        let module = self.module(site.module);
        format!(
            "{} {}",
            self.module_tag(site.module),
            self.token_source(module, site.span)
        )
    }

    fn site_text_full(&self, site: Site<'g>) -> String {
        let module = self.module(site.module);
        format!(
            "{} {}",
            self.module_tag(site.module),
            self.token_source_text(module, site.span.start(), site.span.end())
        )
    }

    fn element_index(&mut self, index: &ElementIndex<Place<'g>>) -> String {
        match index {
            ElementIndex::Literal(literal) => literal.to_string(),
            ElementIndex::Local(place) => self.place_ref(place),
        }
    }

    fn retained_place(&mut self, place: &RetainedPlace<'g>) -> String {
        match place {
            RetainedPlace::Local(place) => format!("Local({})", self.place_ref(place)),
            RetainedPlace::ThroughParameter(place) => {
                format!("ThroughParameter({})", self.place_ref(place))
            }
            RetainedPlace::ThroughTwoHopParameter {
                parameter,
                argument,
            } => format!(
                "ThroughTwoHopParameter parameter={} argument={}",
                self.place_ref(parameter),
                self.place_ref(argument)
            ),
            RetainedPlace::ThroughAlias { descriptor, target } => format!(
                "ThroughAlias descriptor={} target={}",
                self.place_ref(descriptor),
                self.place_ref(target)
            ),
            RetainedPlace::ThroughParameterAlias {
                descriptor,
                parameter,
            } => format!(
                "ThroughParameterAlias descriptor={} parameter={}",
                self.place_ref(descriptor),
                self.place_ref(parameter)
            ),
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
            "{} {} {}",
            self.decl(&provider.implementation.id),
            self.decl(&provider.bridge.id),
            provider.artifact.link()
        )
    }

    fn type_text(&self, ty: &Type<'g>) -> String {
        match ty.as_ref() {
            TypeTerm::Primitive(intrinsic) => intrinsic.name().to_string(),
            TypeTerm::Parameter {
                declaration,
                position,
            } => format!("{}[{}]", self.decl(declaration), position),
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
                    self.decl(declaration)
                } else {
                    let arguments: Vec<String> =
                        arguments.iter().map(|ty| self.type_text(ty)).collect();
                    format!("{}<{}>", self.decl(declaration), arguments.join(", "))
                }
            }
            TypeTerm::Variant {
                parent,
                declaration,
            } => format!("{}.{}", self.type_text(parent), self.decl(declaration)),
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

    fn delivery_frame(&mut self, delivery: &Delivery<'g, Cancellation<'g>>) {
        match delivery {
            Delivery::Unresolved => self.push(0, "enabled frame unresolved".to_string()),
            Delivery::Proved(cancellation) => {
                self.push(0, "enabled frame proved".to_string());
                self.cancellation_facts(cancellation, 2);
            }
            Delivery::Rejected {
                finding_id,
                via_call: _,
            } => {
                let finding = self
                    .report
                    .findings()
                    .get(*finding_id)
                    .expect("a finding of this report");
                let line = format!(
                    "enabled frame rejected finding {} in {}",
                    finding.code(),
                    self.finding_function(finding)
                );
                self.push(0, line);
            }
        }
    }

    fn delivery_call(&mut self, name: &str, delivery: &Delivery<'g, Box<GraphRetainingCall<'g>>>) {
        match delivery {
            Delivery::Unresolved => {
                let line = format!("{name} unresolved");
                self.push(0, line);
            }
            Delivery::Proved(call) => {
                self.push(0, format!("{name} proved"));
                self.graph_retaining_call_facts(call, 2);
            }
            Delivery::Rejected {
                finding_id,
                via_call: _,
            } => {
                let finding = self
                    .report
                    .findings()
                    .get(*finding_id)
                    .expect("a finding of this report");
                let line = format!(
                    "{name} rejected finding {} in {}",
                    finding.code(),
                    self.finding_function(finding)
                );
                self.push(0, line);
            }
        }
    }

    fn graph_retaining_call_facts(&mut self, call: &GraphRetainingCall<'g>, indent: usize) {
        let GraphRetainingCall {
            call: _,
            caller_entry_site,
            on_caller_entry_delivery,
            suspended,
        } = call;
        let line = format!("caller entry at {}", self.site(*caller_entry_site));
        self.push(indent, line);
        self.cancellation_exit("caller entry delivery", on_caller_entry_delivery, indent);
        let SuspendedRetainingFrame {
            arguments,
            destination,
            possible_backing,
            caller_cleanup,
        } = suspended;
        for argument in arguments {
            let CancellationArgument { staged, parameter } = argument;
            let line = format!(
                "argument staged={} parameter={}",
                self.place_ref(staged),
                self.place_ref(parameter)
            );
            self.push(indent, line);
        }
        let line = format!("destination={}", self.place_ref(destination));
        self.push(indent, line);
        for backing in possible_backing {
            let line = format!("possible backing {}", self.place_ref(backing));
            self.push(indent, line);
        }
        if !caller_cleanup.is_empty() {
            self.push(indent, "caller cleanup:".to_string());
            for item in caller_cleanup {
                let text = self.cleanup_text(item);
                self.push(indent + 2, text);
            }
        }
    }

    fn delivery_forwarded(
        &mut self,
        delivery: &Delivery<'g, Box<GraphForwardedRetainingCall<'g>>>,
    ) {
        match delivery {
            Delivery::Unresolved => self.push(0, "forwarded call unresolved".to_string()),
            Delivery::Proved(call) => {
                self.push(0, "forwarded call proved".to_string());
                self.graph_forwarded_call_facts(call, 2);
            }
            Delivery::Rejected {
                finding_id,
                via_call: _,
            } => {
                let finding = self
                    .report
                    .findings()
                    .get(*finding_id)
                    .expect("a finding of this report");
                let line = format!(
                    "forwarded call rejected finding {} in {}",
                    finding.code(),
                    self.finding_function(finding)
                );
                self.push(0, line);
            }
        }
    }

    fn graph_forwarded_call_facts(
        &mut self,
        call: &GraphForwardedRetainingCall<'g>,
        indent: usize,
    ) {
        let GraphForwardedRetainingCall {
            call: _,
            caller_entry_site,
            on_caller_entry_delivery,
            leaf_checkpoint,
            suspended,
        } = call;
        let line = format!("caller entry at {}", self.site(*caller_entry_site));
        self.push(indent, line);
        self.cancellation_exit("caller entry delivery", on_caller_entry_delivery, indent);
        let line = format!("leaf checkpoint at {}", self.site(*leaf_checkpoint));
        self.push(indent, line);
        let SuspendedForwardingFrame {
            argument,
            caller_cleanup,
        } = suspended;
        let CancellationArgument { staged, parameter } = argument;
        let line = format!(
            "argument staged={} parameter={}",
            self.place_ref(staged),
            self.place_ref(parameter)
        );
        self.push(indent, line);
        if !caller_cleanup.is_empty() {
            self.push(indent, "caller cleanup:".to_string());
            for item in caller_cleanup {
                let text = self.cleanup_text(item);
                self.push(indent + 2, text);
            }
        }
    }

    fn delivery_replacement(&mut self, delivery: &Delivery<'g, Box<ReplacementCancellation<'g>>>) {
        match delivery {
            Delivery::Unresolved => self.push(0, "replacement unresolved".to_string()),
            Delivery::Proved(interval) => {
                self.push(0, "replacement proved".to_string());
                self.replacement_interval(interval, 2);
            }
            Delivery::Rejected {
                finding_id,
                via_call: _,
            } => {
                let finding = self
                    .report
                    .findings()
                    .get(*finding_id)
                    .expect("a finding of this report");
                let line = format!(
                    "replacement rejected finding {} in {}",
                    finding.code(),
                    self.finding_function(finding)
                );
                self.push(0, line);
            }
        }
    }

    fn dependency(&mut self, dependency: &Dependency<'g>) {
        let Dependency {
            site,
            declaration,
            contract,
        } = dependency;
        let line = format!(
            "dependency {} {} at {}",
            self.contract(contract),
            self.decl(declaration),
            self.site(*site)
        );
        self.push(0, line);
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
            } => format!("ScopedJoin bridge={}", self.decl(bridge)),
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
            } => format!(
                "FreshResultConstructor variant={} wrapper={}",
                self.decl(variant),
                self.decl(wrapper)
            ),
            DependencyContract::FreshResultErrorDisposal {
                origin: _,
                variant,
                storage_source: _,
            } => format!("FreshResultErrorDisposal variant={}", self.decl(variant)),
            DependencyContract::RetainedErrorDisplay => "RetainedErrorDisplay".to_string(),
        }
    }

    fn list_arrow_frame(&mut self, frame: &ListArrowFrame<'g>, indent: usize) {
        let ListArrowFrame {
            origin,
            invocation,
            body_site,
            environment,
            capture,
            backing,
            incoming_backing,
            result,
            body,
        } = frame;
        let line = format!(
            "origin={} invocation={} body site={}",
            self.site(*origin),
            self.site(*invocation),
            self.site(*body_site)
        );
        self.push(indent, line);
        let line = format!(
            "environment={} capture={} backing={} incoming backing={} result={}",
            self.place_ref(environment),
            self.place_ref(capture),
            self.place_ref(backing),
            self.place_ref(incoming_backing),
            self.place_ref(result)
        );
        self.push(indent, line);
        self.push(indent + 2, "body:".to_string());
        self.mir(body, indent + 4, &BTreeMap::new(), &BTreeMap::new());
    }

    fn scoped_join_frame(&mut self, frame: &ScopedJoinFrame<'g>, indent: usize) {
        let ScopedJoinFrame {
            origin,
            invocation,
            body_site,
            environment,
            capture,
            backing,
            incoming_list_backing,
            exclusive,
            result,
            body,
            value,
            result_origin,
        } = frame;
        let line = format!(
            "origin={} invocation={} body site={}",
            self.site(*origin),
            self.site(*invocation),
            self.site(*body_site)
        );
        self.push(indent, line);
        let line = format!(
            "environment={} capture={} backing={} incoming list backing={} exclusive={exclusive} result={}",
            self.place_ref(environment),
            self.option_place(capture),
            self.option_place(backing),
            self.option_place(incoming_list_backing),
            self.place_ref(result)
        );
        self.push(indent, line);
        let origin_text = match result_origin {
            Some(site) => self.site(*site),
            None => "None".to_string(),
        };
        let line = format!("value={value} result origin={origin_text}");
        self.push(indent, line);
        self.push(indent + 2, "body:".to_string());
        self.mir(body, indent + 4, &BTreeMap::new(), &BTreeMap::new());
    }

    fn join_entries(&mut self, entries: &[JoinEntry<'g>], names: &[String], indent: usize) {
        let mut index = 0;
        while index < entries.len() {
            let entry = &entries[index];
            let JoinEntry {
                delivery,
                yielded,
                next,
            } = entry;
            let mut yields = vec![yielded.to_string()];
            let mut end = index + 1;
            while end < entries.len()
                && entries[end].delivery == *delivery
                && format!("{:?}", entries[end].next) == format!("{:?}", next)
            {
                yields.push(entries[end].yielded.to_string());
                end += 1;
            }
            let delivery_text = join_delivery_text(delivery);
            let mut line = String::from("entry");
            if !delivery_text.is_empty() {
                line.push_str(&format!(" delivery={delivery_text}"));
            }
            line.push_str(&format!(" yielded={}", yields.join(",")));
            match next {
                JoinNext::Waiting(target) => {
                    let name: String = names
                        .get(*target)
                        .cloned()
                        .expect("a waiting state of this join");
                    self.push(indent, format!("{line} waiting {name}"));
                }
                other => {
                    self.push(indent, line);
                    self.join_next(other, indent + 2, names);
                }
            }
            index = end;
        }
    }

    fn compact_state_name(&mut self, wait: &JoinWait<'g>, hoisted: &[bool; 4]) -> String {
        let JoinWait {
            delivery,
            deferred,
            children,
            stop_requested,
            initialized_results,
            retained_backings,
            environment_backings,
            exclusive_backings,
            retained_results,
            successors: _,
        } = wait;
        let mut parts = Vec::new();
        let delivery_text = join_delivery_text(delivery);
        if !delivery_text.is_empty() {
            parts.push(delivery_text);
        }
        if *deferred {
            parts.push("deferred".to_string());
        }
        let child_states: Vec<String> = children.iter().map(|c| format!("{c:?}")).collect();
        if child_states.iter().any(|s| s != "Entry") {
            parts.push(child_states.join(", "));
        }
        for (i, &stop) in stop_requested.iter().enumerate() {
            if stop {
                parts.push(format!("stop {i}"));
            }
        }
        for (i, &init) in initialized_results.iter().enumerate() {
            if init {
                parts.push(format!("result {i}"));
            }
        }
        for (index, (name, list)) in [
            ("retained backings", retained_backings),
            ("environment backings", environment_backings),
            ("exclusive backings", exclusive_backings),
            ("retained results", retained_results),
        ]
        .into_iter()
        .enumerate()
        {
            if hoisted[index] {
                continue;
            }
            if list.iter().any(Option::is_some) {
                let places: Vec<String> = list.iter().map(|p| self.option_place(p)).collect();
                parts.push(format!("{name}=[{}]", places.join(",")));
            }
        }
        if parts.is_empty() {
            "[]".to_string()
        } else {
            format!("[{}]", parts.join(" | "))
        }
    }

    fn join_wait(&mut self, wait: &JoinWait<'g>, names: &[String], index: usize, indent: usize) {
        let name = names
            .get(index)
            .cloned()
            .expect("a waiting state of this join");
        self.push(indent, format!("wait {name}"));
        let mut consumed = vec![false; wait.successors.len()];
        for (position, (event, next)) in wait.successors.iter().enumerate() {
            if consumed[position] {
                continue;
            }
            if let JoinEvent::EnterChild {
                slot,
                yielded: false,
            } = event
                && let Some((other, _)) =
                    wait.successors.iter().enumerate().skip(position + 1).find(
                        |(other, (other_event, other_next))| {
                            !consumed[*other]
                                && matches!(
                                    other_event,
                                    JoinEvent::EnterChild {
                                        slot: other_slot,
                                        yielded: true
                                    } if *other_slot == *slot
                                )
                                && format!("{other_next:?}") == format!("{next:?}")
                        },
                    )
            {
                consumed[other] = true;
                let text = format!("EnterChild slot={slot} yielded=false,true");
                self.join_successor(text, next, names, index, indent + 2);
                continue;
            }
            let text = join_event_text(event);
            self.join_successor(text, next, names, index, indent + 2);
        }
    }

    fn join_successor(
        &mut self,
        text: String,
        next: &JoinNext<'g>,
        names: &[String],
        index: usize,
        indent: usize,
    ) {
        match next {
            JoinNext::Waiting(target) => {
                if *target == index {
                    self.push(indent, format!("{text} stays"));
                    return;
                }
                let name: String = names
                    .get(*target)
                    .cloned()
                    .expect("a waiting state of this join");
                self.push(indent, format!("{text} waiting {name}"));
            }
            other => {
                self.push(indent, text);
                self.join_next(other, indent + 2, names);
            }
        }
    }

    fn join_next(&mut self, next: &JoinNext<'g>, indent: usize, names: &[String]) {
        match next {
            JoinNext::Waiting(index) => {
                let name: String = names
                    .get(*index)
                    .cloned()
                    .expect("a waiting state of this join");
                let line = format!("waiting {name}");
                self.push(indent, line);
            }
            JoinNext::Publish {
                delivery,
                transfers,
                retained_results,
            } => {
                let mut pairs = Vec::new();
                for (actual, member) in transfers {
                    pairs.push(format!(
                        "({},{})",
                        self.place_ref(actual),
                        self.place_ref(member)
                    ));
                }
                let retained: Vec<String> = retained_results
                    .iter()
                    .map(|p| self.option_place(p))
                    .collect();
                let delivery_text = join_delivery_text(delivery);
                let mut line = String::from("publish");
                if !delivery_text.is_empty() {
                    line.push_str(&format!(" delivery={delivery_text}"));
                }
                line.push_str(&format!(
                    " transfers=[{}] retained results=[{}]",
                    pairs.join(", "),
                    retained.join(", ")
                ));
                self.push(indent, line);
            }
            JoinNext::Cancel { retired } => {
                self.push(indent, "cancel".to_string());
                for (slot, cleanup) in retired.iter().enumerate() {
                    match cleanup {
                        Some(cleanup) => {
                            let text = self.cleanup_text(cleanup);
                            let line = format!("slot {slot}: {text}");
                            self.push(indent + 2, line);
                        }
                        None => {
                            let line = format!("slot {slot}: none");
                            self.push(indent + 2, line);
                        }
                    }
                }
            }
            JoinNext::CancelBeforeCommit => self.push(indent, "cancel before commit".to_string()),
        }
    }
}

fn join_delivery_text(delivery: &JoinDelivery) -> String {
    let mut flags = Vec::new();
    if delivery.enabled {
        flags.push("enabled");
    }
    if delivery.pending {
        flags.push("pending");
    }
    flags.join(" ")
}

fn join_event_text(event: &JoinEvent) -> String {
    match event {
        JoinEvent::EnterChild { slot, yielded } => {
            format!("EnterChild slot={slot} yielded={yielded}")
        }
        JoinEvent::StageResult(slot) => format!("StageResult({slot})"),
        JoinEvent::EndChildView(slot) => format!("EndChildView({slot})"),
        JoinEvent::CleanChildEnvironment(slot) => {
            format!("CleanChildEnvironment({slot})")
        }
        JoinEvent::FinishChild(slot) => format!("FinishChild({slot})"),
        JoinEvent::RequestStop => "RequestStop".to_string(),
        JoinEvent::YieldWhileWaiting => "YieldWhileWaiting".to_string(),
    }
}

struct HoistedLists<'w, 'g> {
    retained_backings: Option<&'w [Option<Place<'g>>; 2]>,
    environment_backings: Option<&'w [Option<Place<'g>>; 2]>,
    exclusive_backings: Option<&'w [Option<Place<'g>>; 2]>,
    retained_results: Option<&'w [Option<Place<'g>>; 2]>,
}

fn join_constant_lists<'w, 'g>(waiting: &'w [JoinWait<'g>]) -> HoistedLists<'w, 'g> {
    fn pick<'w, 'g>(
        waiting: &'w [JoinWait<'g>],
        f: fn(&'w JoinWait<'g>) -> &'w [Option<Place<'g>>; 2],
    ) -> Option<&'w [Option<Place<'g>>; 2]> {
        let mut iter = waiting.iter().map(f);
        let first = iter.next()?;
        let first_text = format!("{first:?}");
        if !iter.all(|other| format!("{other:?}") == first_text) {
            return None;
        }
        if !first.iter().any(Option::is_some) {
            return None;
        }
        Some(first)
    }
    HoistedLists {
        retained_backings: pick(waiting, |wait| &wait.retained_backings),
        environment_backings: pick(waiting, |wait| &wait.environment_backings),
        exclusive_backings: pick(waiting, |wait| &wait.exclusive_backings),
        retained_results: pick(waiting, |wait| &wait.retained_results),
    }
}
