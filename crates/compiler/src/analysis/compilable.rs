//! The compilable-program rule: whether a loaded program may be compiled yet.
//!
//! A program is compilable when its entry startup and every body reachable
//! from it lower to ordinary MIR the backend admits, although the whole graph
//! has no complete state, every construct in those bodies is one the backend
//! lowers ([`capability::Shape`]), and no reached body carries the
//! cancellation guard's mark. Typed and result-use analysis check unreachable
//! code; ownership does not analyse a region no feasible edge reaches. This
//! module is the one place the backend and the CLI ask; neither decides
//! compilability itself. [`ProgramAnalysis`] is the entry point for a typed
//! report with or without a receipt.
pub mod capability;
pub mod messages;

use super::declarations::Budget;
use super::ordinary::DeclarationIssue;
use super::{
    AnalysisLimits, Declaration, Run, Statistics,
    ownership::{
        Dependency, DependencyContract, ElementDisposal, Finding, GraphCompletion, GraphReport,
        LimitedGraph, Mir, Operation, RootReport, Terminator, Unresolved, analyze_ownership,
    },
    scalars::{BodyOwner, Site},
    typed::{CollectionOperation, CoreBlocker, RejectionLists, TypedCompletion, TypedReport},
};
use crate::loader::{
    DeclarationId, DeclarationKind, Graph, Module, ModuleKey, Origin, keyed, keyed::PathMap,
};
use crate::parser::{NodeId, NodeKind, Syntax};
use crate::source::Span;
use capability::{
    Facts, Shape, Shapes, first_unadmitted, first_unadmitted_instance, same_declaration,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsStr;

type Work<T> = Result<T, ()>;

/// The diagnostic code for valid source whose shape the compiler cannot compile
/// yet. It is not a source error: report it for [`Blocker::Incomplete`] under
/// driver status 1, with the blocking span.
pub const UNSUPPORTED_SHAPE: &str = "R0605";
const CLOSED_CONSTRUCTOR_REPLACED: &str = "R0503";

/// The answer to "may this program be compiled?".
#[derive(Debug)]
pub enum Compilability<'r, 'g> {
    Compilable(CompilableProgram<'r, 'g>),
    Blocked(Blocker<'r, 'g>),
}

/// Why a program is not compilable. Each variant is reported as itself: a
/// blocker never stands in for another.
#[derive(Debug)]
pub enum Blocker<'r, 'g> {
    /// Valid source whose reachable shape the compiler cannot compile yet, at
    /// the first blocking span: a body whose ordinary MIR is not `Checked`, an
    /// edge the walk does not follow, a call to a body whose cancellation
    /// delivery the analysis left unresolved, or a construct the backend does
    /// not lower ([`capability::Shape`]). Report it under [`UNSUPPORTED_SHAPE`].
    Incomplete { site: Site<'g> },
    /// The source carries findings. Typed and result-use analysis check
    /// unreachable code, so their findings stand wherever the code is;
    /// ownership does not analyse a region no feasible edge reaches, so it
    /// reports no finding there. Every finding, in source order.
    SourceRejected { findings: Vec<&'r Finding<'g>> },
    /// A cap ran out, in the analysis or in this rule. Nothing else is read
    /// from the report.
    ResourceLimit { statistics: Statistics },
    /// Typed analysis rejected the source, so ownership analysis did not run.
    /// `findings` are the located typed findings in source order; it is empty
    /// when the rejection comes from a finding the typed report does not
    /// locate. A typed report that could not finish but published located
    /// findings blocks here too: a finding is never reported as
    /// [`UNSUPPORTED_SHAPE`]. Every kind of finding typed analysis rejects on
    /// is located.
    TypedRejected { findings: Vec<TypedFinding<'g>> },
    /// Typed analysis could not finish and published no site to name. Report
    /// it as an incomplete analysis, not as [`UNSUPPORTED_SHAPE`].
    TypedUnlocated { core_blockers: Vec<CoreBlocker> },
}

/// A finding of typed analysis: its code, where it is and what it is.
#[derive(Debug)]
pub struct TypedFinding<'g> {
    pub code: &'static str,
    pub site: Place<'g>,
    pub description: &'static str,
    pub help: Option<&'static str>,
}

/// The source text a typed finding points at.
#[derive(Clone, Copy, Debug)]
pub struct Place<'g> {
    pub module: &'g ModuleKey,
    pub span: &'g Span,
}

impl<'g> From<Site<'g>> for Place<'g> {
    fn from(site: Site<'g>) -> Self {
        Self {
            module: site.module,
            span: site.span,
        }
    }
}

/// A body the rule admits for an accepted program, with its ordinary MIR.
/// A cancellation-marked root never appears in an accepted program: a program
/// that reaches one is refused with [`UNSUPPORTED_SHAPE`] at the call to it.
#[derive(Debug)]
pub struct CheckedBody<'r, 'g> {
    root: &'r RootReport<'g>,
    mir: &'r Mir<'g>,
}

impl<'r, 'g> CheckedBody<'r, 'g> {
    pub fn owner(&self) -> BodyOwner<'g> {
        self.root.owner()
    }
    pub fn site(&self) -> Site<'g> {
        self.root.site()
    }
    pub fn mir(&self) -> &'r Mir<'g> {
        self.mir
    }
}

/// The entry startup and every body reachable from it, all built from shapes
/// the backend lowers and none of them carrying the cancellation guard's mark:
/// a program that reaches a marked root or one of its callers is refused with
/// [`UNSUPPORTED_SHAPE`] at the call. Reachable bodies appear once, in
/// breadth-first discovery order from the startup, following each body's
/// dependencies in report order.
#[derive(Debug)]
pub struct CompilableProgram<'r, 'g> {
    startup: CheckedBody<'r, 'g>,
    functions: Vec<CheckedBody<'r, 'g>>,
    shapes: BTreeSet<Shape>,
    statistics: Statistics,
}

impl<'r, 'g> CompilableProgram<'r, 'g> {
    pub fn startup(&self) -> &CheckedBody<'r, 'g> {
        &self.startup
    }
    /// Every function or implementation reachable from the startup, excluding
    /// the startup itself.
    pub fn functions(&self) -> &[CheckedBody<'r, 'g>] {
        &self.functions
    }
    /// Every shape the program uses, each once.
    pub fn shapes(&self) -> &BTreeSet<Shape> {
        &self.shapes
    }
    /// What the rule itself spent deciding, apart from the analysis it read.
    pub fn statistics(&self) -> Statistics {
        self.statistics
    }
}

/// The answer to "may this program's expectations be run as tests?".
#[derive(Debug)]
pub enum TestCompilability<'r, 'g> {
    Testable(TestProgram<'r, 'g>),
    Blocked(Blocker<'r, 'g>),
}

/// One expectation of the loaded program, with its checked body and the
/// expression it asserts.
#[derive(Debug)]
pub struct Expectation<'r, 'g> {
    body: CheckedBody<'r, 'g>,
    expression: Site<'g>,
    comparison: Option<Comparison<'g>>,
}

impl<'r, 'g> Expectation<'r, 'g> {
    pub fn body(&self) -> &CheckedBody<'r, 'g> {
        &self.body
    }
    /// The span of the expression the expectation asserts, as written
    /// (grouping included), without `expect` and the semicolon.
    pub fn span(&self) -> &'g Span {
        self.expression.span
    }
    pub fn text(&self) -> std::borrow::Cow<'g, str> {
        String::from_utf8_lossy(self.span().bytes())
    }
    /// Whether the expectation's expression is a top-level comparison, with
    /// the operator and both operand spans. `None` for every other
    /// expectation. The backend and the CLI both read this one decision;
    /// neither decides from MIR shape or syntax.
    pub fn comparison(&self) -> Option<Comparison<'g>> {
        self.comparison
    }
}

/// Whether an expectation's expression is a top-level comparison, with the
/// operator and both operand spans. One decision per expectation, published
/// by the test rule when the program is assembled; a reader that needs to
/// know whether the expectation reports its operands reads this.
#[derive(Clone, Copy, Debug)]
pub struct Comparison<'g> {
    operator: ComparisonOperator,
    left: &'g Span,
    right: &'g Span,
    site: NodeId,
}

impl<'g> Comparison<'g> {
    pub fn operator(&self) -> ComparisonOperator {
        self.operator
    }
    /// The source spans of the left and right operands, as written.
    pub fn operand_spans(&self) -> [&'g Span; 2] {
        [self.left, self.right]
    }
    /// The node of the comparison expression itself, with grouping removed.
    pub fn site(&self) -> NodeId {
        self.site
    }
}

/// The six comparison operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComparisonOperator {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

/// Every expectation of the loaded program and every body they reach.
#[derive(Debug)]
pub struct TestProgram<'r, 'g> {
    expectations: Vec<Expectation<'r, 'g>>,
    functions: Vec<CheckedBody<'r, 'g>>,
    shapes: BTreeSet<Shape>,
    statistics: Statistics,
}

impl<'r, 'g> TestProgram<'r, 'g> {
    pub fn expectations(&self) -> &[Expectation<'r, 'g>] {
        &self.expectations
    }
    pub fn functions(&self) -> &[CheckedBody<'r, 'g>] {
        &self.functions
    }
    pub fn shapes(&self) -> &BTreeSet<Shape> {
        &self.shapes
    }
    pub fn statistics(&self) -> Statistics {
        self.statistics
    }
}

/// The front end of one loaded program, read by the compilable-program rule:
/// the typed report and, when typed analysis granted a receipt, the ownership
/// graph built from it.
pub struct ProgramAnalysis<'t, 'g> {
    graph: &'g Graph,
    typed: &'t TypedReport<'g>,
    ownership: Option<Run<GraphReport<'g>, LimitedGraph<'g>>>,
    limits: AnalysisLimits,
}

impl<'t, 'g> ProgramAnalysis<'t, 'g> {
    /// Run ownership analysis on a typed report that has a receipt. `graph` is
    /// the loaded graph `typed` was built from. The rule that reads the
    /// reports takes the same `limits` as its own budget.
    pub fn new(graph: &'g Graph, typed: &'t TypedReport<'g>, limits: AnalysisLimits) -> Self {
        let ownership = typed
            .receipt()
            .map(|receipt| analyze_ownership(&receipt, limits));
        Self {
            graph,
            typed,
            ownership,
            limits,
        }
    }

    /// Decide compilability once for the whole front end: the typed report's
    /// own blocker when it grants no receipt, otherwise [`compilable_program`]
    /// on the ownership report.
    pub fn compilability(&self) -> Compilability<'_, 'g> {
        match &self.ownership {
            Some(Run::Finished(report)) => {
                compilable_program(self.graph, self.typed, report, self.limits)
            }
            Some(Run::ResourceLimit(limited)) => Compilability::Blocked(Blocker::ResourceLimit {
                statistics: limited.statistics(),
            }),
            None => {
                let mut budget = budget(self.limits);
                match typed_blocker(self.typed, &mut budget) {
                    Ok(blocker) => Compilability::Blocked(blocker),
                    Err(()) => spent(&budget),
                }
            }
        }
    }

    /// Decide once for the whole front end whether the expectations may be run
    /// as tests.
    pub fn test_compilability(&self) -> TestCompilability<'_, 'g> {
        match &self.ownership {
            Some(Run::Finished(report)) => {
                compilable_tests(self.graph, self.typed, report, self.limits)
            }
            Some(Run::ResourceLimit(limited)) => {
                TestCompilability::Blocked(Blocker::ResourceLimit {
                    statistics: limited.statistics(),
                })
            }
            None => {
                let mut budget = budget(self.limits);
                match typed_blocker(self.typed, &mut budget) {
                    Ok(blocker) => TestCompilability::Blocked(blocker),
                    Err(()) => TestCompilability::Blocked(Blocker::ResourceLimit {
                        statistics: budget.statistics,
                    }),
                }
            }
        }
    }
}

fn budget(limits: AnalysisLimits) -> Budget {
    Budget {
        limits,
        statistics: Statistics::default(),
    }
}

/// Why the ownership analysis did not fully check one application function.
#[derive(Clone, Copy, Debug)]
pub enum UncheckedReason<'g> {
    /// The analysis stopped at this construct.
    Construct(Site<'g>),
    /// The whole declaration is the block; no inner construct was located.
    Declaration,
    /// A cancellation check gave no answer for the function.
    Cancellation,
    /// An implement dispose body with no active disposer frame: no code the
    /// analysis could follow drops a value known to be of this type.
    DisposeWithoutFrame,
}

/// An application function the ownership analysis did not fully check.
/// `site` is the primary location: the function's name, or for an implement
/// body the declaration itself. `implementation` marks an implement body,
/// whose `name` is the family name from its signature when it has one.
/// `reason` says why the body is unchecked and, for a construct, where the
/// analysis stopped.
#[derive(Clone, Copy, Debug)]
pub struct UncheckedFunction<'g> {
    pub name: Option<&'g str>,
    pub site: Site<'g>,
    pub implementation: bool,
    pub reason: UncheckedReason<'g>,
}

fn name_span(syntax: &Syntax, declaration: NodeId) -> Option<&Span> {
    let signature = syntax.nodes[declaration].children.first()?;
    syntax.nodes[*signature]
        .children
        .iter()
        .map(|&child| &syntax.nodes[child])
        .find(|node| matches!(node.kind, NodeKind::Name | NodeKind::QualifiedName))
        .map(|node| &node.span)
}

type DeclarationKey<'g> = (Origin, &'g str, usize, DeclarationKind);

fn declaration_key(id: &DeclarationId) -> DeclarationKey<'_> {
    (id.module.origin, &id.module.path, id.start, id.kind)
}

impl<'t, 'g> ProgramAnalysis<'t, 'g> {
    /// Every application function declaration or implement body the ownership
    /// analysis did not fully check, in source order. Returns an empty list
    /// when the ownership run did not finish. On a program both modes accept,
    /// these are the functions not reached from startup or an expectation: a
    /// reached one is refused instead. A function unchecked only through a
    /// callee it calls is absent: the callee is named instead. An implement
    /// body an active disposer frame checked is absent. Standard-library
    /// declarations are never listed.
    pub fn unchecked_functions(&self) -> Vec<UncheckedFunction<'g>> {
        let Some(Run::Finished(report)) = &self.ownership else {
            return Vec::new();
        };
        let mut active: BTreeMap<DeclarationKey<'g>, &RootReport<'g>> = BTreeMap::new();
        for frame in report.active_disposers() {
            if let BodyOwner::Declaration(id) = frame.owner() {
                active.insert(declaration_key(id), frame);
            }
        }
        let mut disposers: BTreeSet<DeclarationKey<'g>> = BTreeSet::new();
        if let Some(role) = self.typed.dispose_role()
            && let Some(family) = self.typed.inventory().captured_family(&role.id)
        {
            for body in &family.implementations {
                disposers.insert(declaration_key(&body.source.declaration));
            }
        }
        let mut declarations: BTreeMap<DeclarationKey<'g>, (&'g Module, &'g Declaration)> =
            BTreeMap::new();
        for module in self.graph.modules() {
            if module.key.origin != Origin::Application {
                continue;
            }
            for declaration in &module.declarations {
                declarations.insert(declaration_key(&declaration.id), (module, declaration));
            }
        }
        report
            .roots()
            .iter()
            .filter_map(|root| self.unchecked_function(root, &active, &disposers, &declarations))
            .collect()
    }

    /// Application match arms the ownership analysis found can never be
    /// selected, in source order. Empty when the ownership run did not finish.
    pub fn dead_arms(&self) -> Vec<Site<'g>> {
        let Some(Run::Finished(report)) = &self.ownership else {
            return Vec::new();
        };
        let mut sites: Vec<Site<'g>> = report
            .dead_arms()
            .iter()
            .filter(|site| site.module.origin == Origin::Application)
            .copied()
            .collect();
        sites.sort_by(|a, b| site_order(a).cmp(&site_order(b)));
        sites.dedup_by(|a, b| a.node == b.node && a.module == b.module);
        sites
    }

    fn unchecked_function(
        &self,
        root: &RootReport<'g>,
        active: &BTreeMap<DeclarationKey<'g>, &RootReport<'g>>,
        disposers: &BTreeSet<DeclarationKey<'g>>,
        declarations: &BTreeMap<DeclarationKey<'g>, (&'g Module, &'g Declaration)>,
    ) -> Option<UncheckedFunction<'g>> {
        if root.site().module.origin != Origin::Application {
            return None;
        }
        let BodyOwner::Declaration(id) = root.owner() else {
            return None;
        };
        if !matches!(
            id.kind,
            DeclarationKind::Function | DeclarationKind::Implementation
        ) {
            return None;
        }
        let implementation = id.kind == DeclarationKind::Implementation;
        let frame = if implementation {
            active.get(&declaration_key(id)).copied()
        } else {
            None
        };
        let judge = frame.unwrap_or(root);
        if !judge.own_blocked() && judge.unresolved() != Unresolved::Own {
            return None;
        }
        let (module, declaration) = *declarations.get(&declaration_key(id))?;
        let name = match declaration.name.as_deref() {
            Some(name) => Some(name),
            None if implementation => name_span(&module.syntax, declaration.node)
                .and_then(|span| std::str::from_utf8(span.bytes()).ok()),
            None => None,
        };
        let span = match (implementation, name) {
            (true, _) | (false, None) => &declaration.span,
            (false, Some(_)) => {
                name_span(&module.syntax, declaration.node).unwrap_or(&declaration.span)
            }
        };
        let declaration_span = root.site().span;
        let reason =
            if implementation && frame.is_none() && disposers.contains(&declaration_key(id)) {
                UncheckedReason::DisposeWithoutFrame
            } else if judge.own_blocked() {
                match judge.blocked_at() {
                    Some(blocked)
                        if blocked.span.snapshot().identity()
                            != declaration_span.snapshot().identity()
                            || blocked.span.start() != declaration_span.start()
                            || blocked.span.end() != declaration_span.end() =>
                    {
                        UncheckedReason::Construct(blocked)
                    }
                    _ => UncheckedReason::Declaration,
                }
            } else {
                UncheckedReason::Cancellation
            };
        Some(UncheckedFunction {
            name,
            site: Site {
                module: root.site().module,
                node: declaration.node,
                span,
            },
            implementation,
            reason,
        })
    }
}

fn spent<'r, 'g>(budget: &Budget) -> Compilability<'r, 'g> {
    Compilability::Blocked(Blocker::ResourceLimit {
        statistics: budget.statistics,
    })
}

fn typed_blocker<'r, 'g>(typed: &TypedReport<'g>, budget: &mut Budget) -> Work<Blocker<'r, 'g>> {
    Ok(match typed.completion() {
        TypedCompletion::SourceRejected => Blocker::TypedRejected {
            findings: typed_findings(typed, budget)?,
        },
        TypedCompletion::Incomplete => {
            let findings = typed_findings(typed, budget)?;
            if !findings.is_empty() {
                return Ok(Blocker::TypedRejected { findings });
            }
            match first_blocking_site(typed, budget)? {
                Some(site) => Blocker::Incomplete { site },
                None => {
                    budget.reserve(typed.core_blockers().len())?;
                    Blocker::TypedUnlocated {
                        core_blockers: typed.core_blockers().to_vec(),
                    }
                }
            }
        }
        TypedCompletion::Checked => unreachable!("a checked typed report grants a receipt"),
    })
}

type SiteOrder<'a> = (Origin, &'a String, usize, usize);

fn site_order<'a>(site: &Site<'a>) -> SiteOrder<'a> {
    place_order(site.module, site.span)
}

fn place_order<'a>(module: &'a ModuleKey, span: &Span) -> SiteOrder<'a> {
    (module.origin, &module.path, span.start(), span.end())
}

fn charge_sort<'a>(
    modules: impl ExactSizeIterator<Item = &'a ModuleKey>,
    budget: &mut Budget,
) -> Work<()> {
    let len = modules.len();
    for module in modules {
        keyed::charge(module, len, budget)?;
    }
    Ok(())
}

fn first_blocking_site<'g>(typed: &TypedReport<'g>, budget: &mut Budget) -> Work<Option<Site<'g>>> {
    let bodies = typed.bodies();
    let obligations = bodies.obligations().iter().map(|o| o.site);
    let conditional = bodies.conditional_findings().iter().map(|c| c.finding.site);
    let pending = typed
        .result_use()
        .into_iter()
        .flat_map(|uses| uses.pending())
        .map(|pending| pending.site);
    let mut first: Option<Site<'g>> = None;
    for site in obligations.chain(conditional).chain(pending) {
        keyed::charge_probes(site.module, 1, budget)?;
        if first.is_none_or(|known| site_order(&site) < site_order(&known)) {
            first = Some(site);
        }
    }
    Ok(first)
}

fn typed_findings<'g>(typed: &TypedReport<'g>, budget: &mut Budget) -> Work<Vec<TypedFinding<'g>>> {
    let RejectionLists {
        graph,
        body_findings,
        annotation_findings,
        public_interface_findings,
        result_discards,
        declaration_issues,
        conversion_families,
        ownership_overlaps,
        collection_overlaps,
        primitive_protection,
        unprotected_result_constructor,
    } = typed.rejection_lists();
    let mut findings = Vec::new();
    for finding in body_findings {
        add(
            &mut findings,
            budget,
            TypedFinding {
                code: finding.kind.code(),
                site: finding.site.into(),
                description: messages::scalar(finding.kind),
                help: messages::scalar_help(finding.kind),
            },
        )?;
    }
    for finding in annotation_findings.findings() {
        add(
            &mut findings,
            budget,
            TypedFinding {
                code: finding.kind.code(),
                site: Place {
                    module: finding.module,
                    span: finding.span,
                },
                description: messages::annotation(finding.kind),
                help: None,
            },
        )?;
    }
    for finding in public_interface_findings {
        add(
            &mut findings,
            budget,
            TypedFinding {
                code: finding.code(),
                site: finding.site.into(),
                description: messages::interface(finding.kind),
                help: None,
            },
        )?;
    }
    for discard in result_discards {
        add(
            &mut findings,
            budget,
            TypedFinding {
                code: discard.code(),
                site: discard.discard.into(),
                description: messages::discard(discard.kind),
                help: None,
            },
        )?;
    }
    for issue in declaration_issues {
        budget.step(1)?;
        let Some(code) = issue.code() else {
            continue;
        };
        match issue {
            DeclarationIssue::DuplicateMembers { members, .. } => {
                for member in members.iter().skip(1) {
                    add(
                        &mut findings,
                        budget,
                        TypedFinding {
                            code,
                            site: declaration_place(member),
                            description: messages::DUPLICATE_MEMBER,
                            help: None,
                        },
                    )?;
                }
            }
            DeclarationIssue::PreludeSignature { declaration, .. } => add(
                &mut findings,
                budget,
                TypedFinding {
                    code,
                    site: declaration_place(declaration),
                    description: messages::PRELUDE_SIGNATURE,
                    help: None,
                },
            )?,
            DeclarationIssue::InlineCycle { steps } => {
                if let Some(step) = steps.first() {
                    add(
                        &mut findings,
                        budget,
                        TypedFinding {
                            code,
                            site: declaration_place(step.member),
                            description: messages::INLINE_CYCLE,
                            help: None,
                        },
                    )?;
                }
            }
            DeclarationIssue::UnknownLayout { .. } => {}
        }
    }
    for family in conversion_families.values() {
        budget.step(1)?;
        for issue in &family.issues {
            budget.step(1)?;
            let Some(code) = issue.kind.code() else {
                continue;
            };
            add(
                &mut findings,
                budget,
                TypedFinding {
                    code,
                    site: Place {
                        module: &issue.declaration.module,
                        span: issue.span,
                    },
                    description: messages::registration(issue.kind),
                    help: None,
                },
            )?;
        }
    }
    let overlaps = ownership_overlaps
        .iter()
        .map(|overlap| (overlap.code(), overlap.implementation))
        .chain(
            collection_overlaps
                .iter()
                .map(|overlap| (overlap.code(), overlap.implementation)),
        );
    for (code, implementation) in overlaps {
        add(
            &mut findings,
            budget,
            TypedFinding {
                code,
                site: declaration_place(implementation),
                description: messages::OVERLAP,
                help: None,
            },
        )?;
    }
    for scope in primitive_protection {
        budget.step(1 + scope.overlaps.len())?;
        for overlap in &scope.overlaps {
            add(
                &mut findings,
                budget,
                TypedFinding {
                    code: overlap.code(),
                    site: declaration_place(overlap.implementation),
                    description: messages::OVERLAP,
                    help: None,
                },
            )?;
        }
    }
    if let Some(constructor) = unprotected_result_constructor {
        for registration in graph.implementations() {
            budget.step(1)?;
            if !same_declaration(&registration.family, &constructor.id, budget)? {
                continue;
            }
            let Some(at) =
                keyed::module_position(graph.modules(), &registration.declaration.module, budget)?
            else {
                continue;
            };
            let module = &graph.modules()[at];
            add(
                &mut findings,
                budget,
                TypedFinding {
                    code: CLOSED_CONSTRUCTOR_REPLACED,
                    site: Place {
                        module: &module.key,
                        span: &module.syntax.nodes[registration.signature_node].span,
                    },
                    description: messages::CONSTRUCTOR_REGISTRATION,
                    help: None,
                },
            )?;
        }
    }
    charge_sort(findings.iter().map(|finding| finding.site.module), budget)?;
    findings.sort_by(|a, b| {
        (place_order(a.site.module, a.site.span), a.code)
            .cmp(&(place_order(b.site.module, b.site.span), b.code))
    });
    Ok(findings)
}

fn add<'g>(
    findings: &mut Vec<TypedFinding<'g>>,
    budget: &mut Budget,
    finding: TypedFinding<'g>,
) -> Work<()> {
    budget.reserve(1)?;
    findings.push(finding);
    Ok(())
}

fn declaration_place(declaration: &Declaration) -> Place<'_> {
    Place {
        module: &declaration.id.module,
        span: &declaration.span,
    }
}

#[derive(Clone, Copy)]
enum Node {
    Source(usize),
    Disposer(usize),
}

enum Follow {
    Disposer,
    Body,
    Lowered,
}

fn follow<'g>(dependency: &Dependency<'g>) -> Result<Follow, Site<'g>> {
    match dependency.contract {
        DependencyContract::ActiveDisposer => Ok(Follow::Disposer),
        DependencyContract::OrdinaryCall
        | DependencyContract::CallableTransfer(_)
        | DependencyContract::DeclaredSignature
        | DependencyContract::DeclaredOnceInvocation { .. }
        | DependencyContract::DeclaredSharedInvocation { .. } => Ok(Follow::Body),
        DependencyContract::ListTextCollection {
            operation: CollectionOperation::DisposeList,
            ..
        }
        | DependencyContract::ListTextElementDisposal { .. }
        | DependencyContract::ListElementDisposal { .. }
        | DependencyContract::ListLookup { .. } => Ok(Follow::Lowered),
        DependencyContract::SynchronousListArrows { .. }
        | DependencyContract::ScopedJoin { .. }
        | DependencyContract::BuiltinDispose
        | DependencyContract::ProtectedRelease { .. }
        | DependencyContract::ListI32Disposal { .. }
        | DependencyContract::ListI32Iteration { .. }
        | DependencyContract::ListTextCollection { .. }
        | DependencyContract::ListOptionTextCollection { .. }
        | DependencyContract::OptionTextElementDisposal { .. }
        | DependencyContract::ListRecordTextCollection { .. }
        | DependencyContract::RecordTextElementDisposal { .. }
        | DependencyContract::ResultConstructor
        | DependencyContract::FreshResultConstructor { .. }
        | DependencyContract::FreshResultErrorDisposal { .. }
        | DependencyContract::RetainedErrorDisplay => Err(dependency.site),
    }
}

/// The site at which `dependency` blocks the walk without a body to follow,
/// or `None` for a kind the walk follows.
pub fn unfollowed_edge<'g>(dependency: &Dependency<'g>) -> Option<Site<'g>> {
    follow(dependency).err()
}

fn index<'g>(
    roots: &[RootReport<'g>],
    budget: &mut Budget,
) -> Work<PathMap<&'g DeclarationId, usize>> {
    let mut index = PathMap::new();
    for (at, root) in roots.iter().enumerate() {
        budget.step(1)?;
        if let BodyOwner::Declaration(id) = root.owner() {
            budget.reserve(1)?;
            index.insert(id, at, budget)?;
        }
    }
    Ok(index)
}

/// Decide whether the program that `report` describes may be compiled.
/// `graph` is the loaded graph the report was built from; it names the entry
/// whose startup is the program's start. `typed` is the typed report the
/// ownership report was built from, whose facts say what the backend would be
/// asked to lower. `limits` is the rule's own budget.
pub fn compilable_program<'r, 'g>(
    graph: &Graph,
    typed: &TypedReport<'g>,
    report: &'r GraphReport<'g>,
    limits: AnalysisLimits,
) -> Compilability<'r, 'g> {
    let mut budget = budget(limits);
    decide(graph, typed, report, &mut budget).unwrap_or_else(|()| spent(&budget))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Program,
    Tests,
}

fn gate<'r, 'g>(report: &'r GraphReport<'g>, budget: &mut Budget) -> Work<Option<Blocker<'r, 'g>>> {
    match report.completion() {
        GraphCompletion::SourceRejected if !report.findings().is_empty() => {
            let found = report.findings();
            budget.reserve(found.len())?;
            let mut findings: Vec<&Finding<'g>> = found.iter().collect();
            charge_sort(findings.iter().map(|finding| finding.site.module), budget)?;
            findings.sort_by(|a, b| {
                (site_order(&a.site), a.code()).cmp(&(site_order(&b.site), b.code()))
            });
            return Ok(Some(Blocker::SourceRejected { findings }));
        }
        GraphCompletion::SourceRejected | GraphCompletion::Incomplete => {}
    }
    Ok(None)
}

fn decide<'r, 'g>(
    graph: &Graph,
    typed: &TypedReport<'g>,
    report: &'r GraphReport<'g>,
    budget: &mut Budget,
) -> Work<Compilability<'r, 'g>> {
    if let Some(blocker) = gate(report, budget)? {
        return Ok(Compilability::Blocked(blocker));
    }
    let entry = graph.request().entry.file_name();
    let mut start = None;
    for (at, root) in report.roots().iter().enumerate() {
        budget.step(1)?;
        let module = root.site().module;
        if root.owner() == BodyOwner::Startup && module.origin == Origin::Application {
            keyed::charge_probes(module, 1, budget)?;
            if Some(OsStr::new(&module.path)) == entry {
                start = Some(at);
                break;
            }
        }
    }
    let start = start.expect("a finished graph report has a startup root for the entry module");

    let (bodies, shapes) = match reach(graph, typed, report, &[start], Mode::Program, budget)? {
        Ok(reached) => reached,
        Err(blocker) => return Ok(Compilability::Blocked(blocker)),
    };

    budget.reserve(bodies.len())?;
    let mut startup = None;
    let mut functions = Vec::with_capacity(bodies.len());
    for (node, body) in bodies {
        match node {
            Node::Source(at) if at == start => startup = Some(body),
            Node::Source(_) => functions.push(body),
            Node::Disposer(_) => unreachable!("a disposer is not admitted"),
        }
    }
    Ok(Compilability::Compilable(CompilableProgram {
        startup: startup.expect("the walk starts at the startup"),
        functions,
        shapes,
        statistics: budget.statistics,
    }))
}

type Reached<'r, 'g> = (Vec<(Node, CheckedBody<'r, 'g>)>, BTreeSet<Shape>);

#[cfg(test)]
thread_local! {
    static BYPASSED_CAPABILITY_CHECKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn capability_checks_bypassed() -> bool {
    BYPASSED_CAPABILITY_CHECKS.with(|bypassed| bypassed.get())
}

#[cfg(test)]
struct BypassedCapabilityChecks;

#[cfg(test)]
impl BypassedCapabilityChecks {
    fn enable() -> Self {
        BYPASSED_CAPABILITY_CHECKS.with(|bypassed| bypassed.set(true));
        Self
    }
}

#[cfg(test)]
impl Drop for BypassedCapabilityChecks {
    fn drop(&mut self) {
        BYPASSED_CAPABILITY_CHECKS.with(|bypassed| bypassed.set(false));
    }
}

fn reach<'r, 'g>(
    graph: &Graph,
    typed: &TypedReport<'g>,
    report: &'r GraphReport<'g>,
    roots: &[usize],
    mode: Mode,
    budget: &mut Budget,
) -> Work<Result<Reached<'r, 'g>, Blocker<'r, 'g>>> {
    let sources = index(report.roots(), budget)?;
    let disposers = index(report.active_disposers(), budget)?;

    budget.reserve(report.roots().len())?;
    let mut seen_sources = vec![false; report.roots().len()];
    budget.reserve(report.active_disposers().len())?;
    let mut seen_disposers = vec![false; report.active_disposers().len()];
    budget.reserve(roots.len())?;
    let mut queue = VecDeque::new();
    for &root in roots {
        seen_sources[root] = true;
        queue.push_back(Node::Source(root));
    }
    let mut bodies: Vec<(Node, CheckedBody<'r, 'g>)> = Vec::new();
    let mut unresolved = None;
    while let Some(node) = queue.pop_front() {
        budget.step(1)?;
        let root = match node {
            Node::Source(at) => &report.roots()[at],
            Node::Disposer(at) => &report.active_disposers()[at],
        };
        let Some(mir) = root.walked_mir() else {
            return Ok(Err(Blocker::Incomplete {
                site: root.blocked_at().unwrap_or(root.site()),
            }));
        };
        budget.reserve(1)?;
        bodies.push((node, CheckedBody { root, mir }));
        for dependency in root.dependencies() {
            budget.step(1)?;
            let next = match follow(dependency) {
                Err(site) => {
                    return Ok(Err(Blocker::Incomplete { site }));
                }
                Ok(Follow::Lowered) => {
                    if let DependencyContract::ListElementDisposal {
                        element: ElementDisposal::Owner(owner),
                        ..
                    } = dependency.contract
                        && !match typed.bytes_role() {
                            Some(role) => same_declaration(&role.id, owner, budget)?,
                            None => false,
                        }
                    {
                        return Ok(Err(Blocker::Incomplete {
                            site: dependency.site,
                        }));
                    }
                    continue;
                }
                Ok(Follow::Disposer) => disposers
                    .get(dependency.declaration, budget)?
                    .map(|&at| Node::Disposer(at)),
                Ok(Follow::Body) => sources
                    .get(dependency.declaration, budget)?
                    .map(|&at| Node::Source(at)),
            };
            let Some(next) = next else {
                if typed.env_bridge(dependency.declaration).is_some() {
                    continue;
                }
                return Ok(Err(Blocker::Incomplete {
                    site: dependency.site,
                }));
            };
            if unresolved.is_none()
                && let Node::Source(at) = next
                && report.roots()[at].unresolved() == Unresolved::Own
            {
                unresolved = Some(dependency.site);
            }
            let first_seen = match next {
                Node::Source(at) => !std::mem::replace(&mut seen_sources[at], true),
                Node::Disposer(at) => !std::mem::replace(&mut seen_disposers[at], true),
            };
            if first_seen {
                budget.reserve(1)?;
                queue.push_back(next);
            }
        }
    }

    let facts = Facts::new(
        graph,
        typed,
        bodies.iter().map(|(_, body)| body.site().module),
        budget,
    )?;
    let mut shapes = Shapes::default();
    for (at, (node, body)) in bodies.iter().enumerate() {
        budget.step(1)?;
        let unadmitted = match node {
            Node::Disposer(_) => Some(body.site()),
            #[cfg(test)]
            Node::Source(_) if capability_checks_bypassed() => None,
            Node::Source(_) => first_unadmitted(body, at, mode, &facts, &mut shapes, budget)?,
        };
        if let Some(site) = unadmitted {
            return Ok(Err(Blocker::Incomplete { site }));
        }
    }
    if shapes.generic
        && let Some(site) =
            first_unadmitted_instance(&bodies, 0..roots.len(), &facts, &mut shapes, budget)?
    {
        return Ok(Err(Blocker::Incomplete { site }));
    }
    if let Some(site) = unresolved {
        return Ok(Err(Blocker::Incomplete { site }));
    }
    Ok(Ok((bodies, shapes.into_set())))
}

/// Decide whether the expectations of the program that `report` describes may
/// be run as tests. The startup is not a root. `graph`, `typed` and `limits`
/// are as for [`compilable_program`]; each mode builds a fresh budget from the
/// same limits.
pub fn compilable_tests<'r, 'g>(
    graph: &Graph,
    typed: &TypedReport<'g>,
    report: &'r GraphReport<'g>,
    limits: AnalysisLimits,
) -> TestCompilability<'r, 'g> {
    let mut budget = budget(limits);
    match decide_tests(graph, typed, report, &mut budget) {
        Ok(decision) => decision,
        Err(()) => TestCompilability::Blocked(Blocker::ResourceLimit {
            statistics: budget.statistics,
        }),
    }
}

fn expectation_order<'a>(root: &RootReport<'a>) -> (Origin, &'a String, usize) {
    match root.owner() {
        BodyOwner::Declaration(id) => (id.module.origin, &id.module.path, id.start),
        BodyOwner::Startup => unreachable!("an expectation root is a declaration"),
    }
}

fn expectation_roots<'g>(report: &GraphReport<'g>, budget: &mut Budget) -> Work<Vec<usize>> {
    let mut found = Vec::new();
    for (at, root) in report.roots().iter().enumerate() {
        budget.step(1)?;
        if matches!(root.owner(), BodyOwner::Declaration(id) if id.kind == DeclarationKind::Expectation)
        {
            budget.reserve(1)?;
            found.push(at);
        }
    }
    charge_sort(
        found.iter().map(|&at| match report.roots()[at].owner() {
            BodyOwner::Declaration(id) => &id.module,
            BodyOwner::Startup => unreachable!("an expectation root is a declaration"),
        }),
        budget,
    )?;
    found.sort_by(|&a, &b| {
        expectation_order(&report.roots()[a]).cmp(&expectation_order(&report.roots()[b]))
    });
    Ok(found)
}

fn decide_tests<'r, 'g>(
    graph: &Graph,
    typed: &TypedReport<'g>,
    report: &'r GraphReport<'g>,
    budget: &mut Budget,
) -> Work<TestCompilability<'r, 'g>> {
    if let Some(blocker) = gate(report, budget)? {
        return Ok(TestCompilability::Blocked(blocker));
    }
    let roots = expectation_roots(report, budget)?;
    if roots.is_empty() {
        return Ok(TestCompilability::Testable(TestProgram {
            expectations: Vec::new(),
            functions: Vec::new(),
            shapes: BTreeSet::new(),
            statistics: budget.statistics,
        }));
    }
    let (bodies, shapes) = match reach(graph, typed, report, &roots, Mode::Tests, budget)? {
        Ok(reached) => reached,
        Err(blocker) => return Ok(TestCompilability::Blocked(blocker)),
    };
    budget.reserve(bodies.len())?;
    let mut expectations = Vec::with_capacity(roots.len());
    let mut functions = Vec::with_capacity(bodies.len() - roots.len());
    for (at, (node, body)) in bodies.into_iter().enumerate() {
        match node {
            Node::Source(_) if at < roots.len() => {
                budget.step(body.mir().blocks.len())?;
                let expression = body
                    .mir()
                    .blocks
                    .iter()
                    .find(|block| matches!(block.terminator, Terminator::FinishExpectation))
                    .expect("a checked expectation ends in FinishExpectation")
                    .site;
                let comparison = top_level_comparison(graph, body.mir(), expression);
                expectations.push(Expectation {
                    body,
                    expression,
                    comparison,
                })
            }
            Node::Source(_) => functions.push(body),
            Node::Disposer(_) => unreachable!("a disposer is not admitted"),
        }
    }
    Ok(TestCompilability::Testable(TestProgram {
        expectations,
        functions,
        shapes,
        statistics: budget.statistics,
    }))
}

fn top_level_comparison<'g>(
    graph: &Graph,
    mir: &Mir<'g>,
    expression: Site<'g>,
) -> Option<Comparison<'g>> {
    let exported = mir.blocks.iter().find_map(|block| match &block.operation {
        Operation::Export(place) => Some(place),
        _ => None,
    })?;
    let module = graph
        .modules()
        .iter()
        .find(|module| module.key == *expression.module)?;
    let nodes = &module.syntax.nodes;
    let mut node = expression.node;
    while nodes[node].kind == NodeKind::Group {
        node = *nodes[node].children.first()?;
    }
    for block in &mir.blocks {
        if block.site.node != node {
            continue;
        }
        let (operator, left, right, into) = match &block.operation {
            Operation::EqualI32 { left, right, into } => {
                (ComparisonOperator::Equal, left, right, into)
            }
            Operation::NotEqualI32 { left, right, into } => {
                (ComparisonOperator::NotEqual, left, right, into)
            }
            Operation::LessI32 { left, right, into } => {
                (ComparisonOperator::Less, left, right, into)
            }
            Operation::LessEqI32 { left, right, into } => {
                (ComparisonOperator::LessEqual, left, right, into)
            }
            Operation::GreaterI32 { left, right, into } => {
                (ComparisonOperator::Greater, left, right, into)
            }
            Operation::GreaterEqI32 { left, right, into } => {
                (ComparisonOperator::GreaterEqual, left, right, into)
            }
            _ => continue,
        };
        if into.root.node != exported.root.node || !into.path.is_root() {
            continue;
        }
        return Some(Comparison {
            operator,
            left: left.root.span,
            right: right.root.span,
            site: node,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::installed_probe;
    use crate::analysis::typed::analyze_typed;
    use crate::loader::{
        InstalledRequest, Limits, Prelude, Request, Selector, load, load_installed,
    };
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn request(entry: &str) -> Request {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        Request {
            entry: root.join(entry),
            standard_root: root.join("stdlib"),
            prelude: Prelude {
                copy: Selector {
                    module: "core.rill".into(),
                    name: "copy".into(),
                },
                dispose: Selector {
                    module: "core.rill".into(),
                    name: "dispose".into(),
                },
            },
            target: "compilability-boundaries".into(),
            options: BTreeMap::new(),
            test_mode: false,
            limits: Limits::default(),
        }
    }

    fn blocked_compilability<'a, 't, 'g>(analysis: &'a ProgramAnalysis<'t, 'g>) -> Blocker<'a, 'g> {
        match analysis.compilability() {
            Compilability::Blocked(blocker) => blocker,
            Compilability::Compilable(program) => {
                panic!("the rule must block the program, got {program:?}")
            }
        }
    }

    fn blocked_test_compilability<'a, 't, 'g>(
        analysis: &'a ProgramAnalysis<'t, 'g>,
    ) -> Blocker<'a, 'g> {
        match analysis.test_compilability() {
            TestCompilability::Blocked(blocker) => blocker,
            TestCompilability::Testable(program) => {
                panic!("the rule must block the test program, got {program:?}")
            }
        }
    }

    fn receiptless_rule_limits(
        entry: &str,
        decide: for<'a, 't, 'g> fn(&'a ProgramAnalysis<'t, 'g>) -> Blocker<'a, 'g>,
        expect: impl Fn(&Blocker<'_, '_>) -> bool,
        entries_spent: bool,
    ) {
        let graph = load(request(entry)).expect("the program loads");
        let typed = match analyze_typed(&graph, AnalysisLimits::default()) {
            Run::Finished(typed) => typed,
            Run::ResourceLimit(_) => panic!("the default limits finish"),
        };
        assert!(
            typed.receipt().is_none(),
            "the program must carry no receipt"
        );
        let mut budget = budget(AnalysisLimits::default());
        let blocker = typed_blocker(&typed, &mut budget).expect("the rule finds a blocker");
        assert!(
            expect(&blocker),
            "the rule must report the expected blocker"
        );
        let cost = budget.statistics;
        assert!(cost.work >= 1, "the rule spends no work: {cost:?}");
        if entries_spent {
            assert!(cost.entries >= 1, "the rule spends no entries: {cost:?}");
        } else {
            assert_eq!(cost.entries, 0, "the rule spends entries: {cost:?}");
        }
        assert_eq!(cost.max_depth, 0, "the rule spends depth: {cost:?}");
        let exact = AnalysisLimits {
            max_work: cost.work,
            max_entries: cost.entries,
            max_depth: cost.max_depth,
        };
        let measured = format!(
            "{:?}",
            decide(&ProgramAnalysis::new(
                &graph,
                &typed,
                AnalysisLimits::default()
            ))
        );
        let at_exact = format!("{:?}", decide(&ProgramAnalysis::new(&graph, &typed, exact)));
        assert!(
            at_exact == measured,
            "the exact caps change what the rule reports"
        );
        for (base, base_name) in [
            (exact, "the exact base"),
            (AnalysisLimits::default(), "the default base"),
        ] {
            let analysis = ProgramAnalysis::new(
                &graph,
                &typed,
                AnalysisLimits {
                    max_work: cost.work - 1,
                    ..base
                },
            );
            assert!(
                matches!(decide(&analysis), Blocker::ResourceLimit { .. }),
                "the work cap one short on {base_name} does not give the limited variant"
            );
            if entries_spent {
                let analysis = ProgramAnalysis::new(
                    &graph,
                    &typed,
                    AnalysisLimits {
                        max_entries: cost.entries - 1,
                        ..base
                    },
                );
                assert!(
                    matches!(decide(&analysis), Blocker::ResourceLimit { .. }),
                    "the entries cap one short on {base_name} does not give the limited variant"
                );
            }
        }
    }

    #[test]
    fn compilability_without_a_receipt_finishes_at_its_measured_budget_and_gives_the_limited_variant_one_short()
     {
        receiptless_rule_limits(
            "tests/cost/compilable/a-typed-rejected-bool-return.rill",
            blocked_compilability,
            |blocker| matches!(blocker, Blocker::TypedRejected { .. }),
            true,
        );
    }

    #[test]
    fn test_compilability_without_a_receipt_finishes_at_its_measured_budget_and_gives_the_limited_variant_one_short()
     {
        receiptless_rule_limits(
            "tests/cost/compilable/a-typed-rejected-bool-return.rill",
            blocked_test_compilability,
            |blocker| matches!(blocker, Blocker::TypedRejected { .. }),
            true,
        );
    }

    #[test]
    fn compilability_of_an_incomplete_blocker_without_a_receipt_finishes_at_its_measured_budget_and_gives_the_limited_variant_one_short()
     {
        receiptless_rule_limits(
            "tests/cost/boolean-matching/computed-alias-selects-another-place.rill",
            blocked_compilability,
            |blocker| matches!(blocker, Blocker::Incomplete { .. }),
            false,
        );
    }

    #[test]
    fn test_compilability_of_an_incomplete_blocker_without_a_receipt_finishes_at_its_measured_budget_and_gives_the_limited_variant_one_short()
     {
        receiptless_rule_limits(
            "tests/cost/boolean-matching/computed-alias-selects-another-place.rill",
            blocked_test_compilability,
            |blocker| matches!(blocker, Blocker::Incomplete { .. }),
            false,
        );
    }

    const MARKED_U: &str = "function u(slot: &mut &bool, input: &bool, enter: bool): void { let flag = true; if (true) {} *slot = &flag; while (enter) { continue; } *slot = input; }";
    const SAFE_U: &str =
        "function u(slot: &mut &bool, input: &bool, enter: bool): void { *slot = input; }";
    const CALL_U: &[u8] = b"u(&mut slot, &b, false)";

    fn decisions_under_bypass(
        test: &str,
        source: &str,
        verify: impl FnOnce(
            &Compilability<'_, '_>,
            &TestCompilability<'_, '_>,
            &Compilability<'_, '_>,
            &TestCompilability<'_, '_>,
        ),
    ) {
        let Some(root) = installed_probe::probe_root() else {
            return installed_probe::installed_probe(module_path!(), test, source);
        };
        let _bypass = BypassedCapabilityChecks::enable();
        std::fs::write(root.join("main.rill"), source).unwrap();
        let graph = load_installed(InstalledRequest {
            entry: root.join("main.rill"),
            target: env!("RILL_ANALYSIS_TARGET").into(),
            options: BTreeMap::new(),
            test_mode: true,
            limits: Limits::default(),
        })
        .expect("the program loads");
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        let receipt = typed
            .receipt()
            .expect("the checked program carries a receipt");
        let report = analyze_ownership(&receipt, AnalysisLimits::default())
            .expect_finished("the ownership run finishes");
        let program = compilable_program(&graph, &typed, &report, AnalysisLimits::default());
        let tests = compilable_tests(&graph, &typed, &report, AnalysisLimits::default());
        let analysis = ProgramAnalysis::new(&graph, &typed, AnalysisLimits::default());
        verify(
            &program,
            &tests,
            &analysis.compilability(),
            &analysis.test_compilability(),
        );
    }

    fn assert_refusal_at_call(decision: &Compilability<'_, '_>, call: &[u8]) {
        match decision {
            Compilability::Blocked(Blocker::Incomplete { site }) => {
                assert_eq!(site.span.bytes(), call);
            }
            other => panic!("expected the refusal at {call:?}, got {other:?}"),
        }
    }

    fn assert_test_refusal_at_call(decision: &TestCompilability<'_, '_>, call: &[u8]) {
        match decision {
            TestCompilability::Blocked(Blocker::Incomplete { site }) => {
                assert_eq!(site.span.bytes(), call);
            }
            other => panic!("expected the refusal at {call:?}, got {other:?}"),
        }
    }

    fn marked_direct() -> String {
        format!(
            "{MARKED_U}\nlet a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false);\n"
        )
    }

    fn marked_through_one() -> String {
        format!(
            "{MARKED_U}\nfunction w(): void {{ let a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false); }}\nw();\n"
        )
    }

    fn marked_through_two() -> String {
        format!(
            "{MARKED_U}\nfunction w(): void {{ let a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false); }}\nfunction v(): void {{ w(); }}\nv();\n"
        )
    }

    fn expect_through_one() -> String {
        format!(
            "{MARKED_U}\nfunction w(): bool {{ let a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false); return true; }}\nexpect w() == true;\n"
        )
    }

    fn expect_through_two() -> String {
        format!(
            "{MARKED_U}\nfunction w(): bool {{ let a = true; let b = false; let mut slot = &a; u(&mut slot, &b, false); return true; }}\nfunction v(): bool {{ return w(); }}\nexpect v() == true;\n"
        )
    }

    #[test]
    fn the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_compilable_program_direct()
     {
        decisions_under_bypass(
            "the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_compilable_program_direct",
            &marked_direct(),
            |program, _, _, _| {
                assert_refusal_at_call(program, CALL_U);
            },
        );
    }

    #[test]
    fn the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_compilable_program_through_one_function()
     {
        decisions_under_bypass(
            "the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_compilable_program_through_one_function",
            &marked_through_one(),
            |program, _, _, _| {
                assert_refusal_at_call(program, CALL_U);
            },
        );
    }

    #[test]
    fn the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_compilable_program_through_two_functions()
     {
        decisions_under_bypass(
            "the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_compilable_program_through_two_functions",
            &marked_through_two(),
            |program, _, _, _| {
                assert_refusal_at_call(program, CALL_U);
            },
        );
    }

    #[test]
    fn the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_compilable_tests_through_one_function()
     {
        decisions_under_bypass(
            "the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_compilable_tests_through_one_function",
            &expect_through_one(),
            |_, tests, _, _| {
                assert_test_refusal_at_call(tests, CALL_U);
            },
        );
    }

    #[test]
    fn the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_compilable_tests_through_two_functions()
     {
        decisions_under_bypass(
            "the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_compilable_tests_through_two_functions",
            &expect_through_two(),
            |_, tests, _, _| {
                assert_test_refusal_at_call(tests, CALL_U);
            },
        );
    }

    #[test]
    fn the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_program_analysis_compilability_direct()
     {
        decisions_under_bypass(
            "the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_program_analysis_compilability_direct",
            &marked_direct(),
            |_, _, compilability, _| {
                assert_refusal_at_call(compilability, CALL_U);
            },
        );
    }

    #[test]
    fn the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_program_analysis_compilability_through_one_function()
     {
        decisions_under_bypass(
            "the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_program_analysis_compilability_through_one_function",
            &marked_through_one(),
            |_, _, compilability, _| {
                assert_refusal_at_call(compilability, CALL_U);
            },
        );
    }

    #[test]
    fn the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_program_analysis_compilability_through_two_functions()
     {
        decisions_under_bypass(
            "the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_program_analysis_compilability_through_two_functions",
            &marked_through_two(),
            |_, _, compilability, _| {
                assert_refusal_at_call(compilability, CALL_U);
            },
        );
    }

    #[test]
    fn the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_program_analysis_test_compilability_through_one_function()
     {
        decisions_under_bypass(
            "the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_program_analysis_test_compilability_through_one_function",
            &expect_through_one(),
            |_, _, _, testability| {
                assert_test_refusal_at_call(testability, CALL_U);
            },
        );
    }

    #[test]
    fn the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_program_analysis_test_compilability_through_two_functions()
     {
        decisions_under_bypass(
            "the_refusal_of_a_reached_marked_function_is_unreachable_through_the_binary_today_program_analysis_test_compilability_through_two_functions",
            &expect_through_two(),
            |_, _, _, testability| {
                assert_test_refusal_at_call(testability, CALL_U);
            },
        );
    }

    #[test]
    fn the_safe_controls_of_the_same_signature_are_accepted_under_the_same_bypass_unreachable_through_the_binary_today()
     {
        for source in [
            marked_direct().replace(MARKED_U, SAFE_U),
            marked_through_one().replace(MARKED_U, SAFE_U),
            expect_through_one().replace(MARKED_U, SAFE_U),
            expect_through_two().replace(MARKED_U, SAFE_U),
        ] {
            decisions_under_bypass(
                "the_safe_controls_of_the_same_signature_are_accepted_under_the_same_bypass_unreachable_through_the_binary_today",
                &source,
                |program, tests, compilability, testability| {
                    assert!(
                        matches!(program, Compilability::Compilable(_)),
                        "{program:?}"
                    );
                    assert!(matches!(tests, TestCompilability::Testable(_)), "{tests:?}");
                    assert!(
                        matches!(compilability, Compilability::Compilable(_)),
                        "{compilability:?}"
                    );
                    assert!(
                        matches!(testability, TestCompilability::Testable(_)),
                        "{testability:?}"
                    );
                },
            );
        }
    }

    #[test]
    fn the_typed_unlocated_reserve_stops_a_program_one_entry_short() {
        let root = std::env::temp_dir().join(format!("rill-unlocated-{}", std::process::id()));
        std::fs::create_dir_all(root.join("ministd")).unwrap();
        std::fs::write(
            root.join("ministd/core.rill"),
            "export function copy<T>(value: &T): T;\nexport function dispose<T>(value: T): void;\n",
        )
        .unwrap();
        std::fs::write(root.join("main.rill"), "").unwrap();
        let mut r = request("main.rill");
        r.standard_root = root.join("ministd");
        r.entry = root.join("main.rill");
        let graph = load(r).expect("loads");
        let typed = analyze_typed(&graph, AnalysisLimits::default()).expect_finished("typed");
        assert!(typed.receipt().is_none());
        let mut b = budget(AnalysisLimits::default());
        let blocker = typed_blocker(&typed, &mut b).unwrap();
        assert!(
            matches!(blocker, Blocker::TypedUnlocated { .. }),
            "{blocker:?}"
        );
        let short = AnalysisLimits {
            max_entries: b.statistics.entries - 1,
            ..AnalysisLimits::default()
        };
        assert!(matches!(
            blocked_compilability(&ProgramAnalysis::new(&graph, &typed, short)),
            Blocker::ResourceLimit { .. }
        ));
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn unchecked_of(source: &str, test: &str, verify: impl FnOnce(&ProgramAnalysis<'_, '_>)) {
        let Some(root) = installed_probe::probe_root() else {
            return installed_probe::installed_probe(module_path!(), test, source);
        };
        std::fs::write(root.join("main.rill"), source).unwrap();
        let graph = load_installed(InstalledRequest {
            entry: root.join("main.rill"),
            target: env!("RILL_ANALYSIS_TARGET").into(),
            options: BTreeMap::new(),
            test_mode: false,
            limits: Limits::default(),
        })
        .expect("the program loads");
        let typed = analyze_typed(&graph, AnalysisLimits::default())
            .expect_finished("the typed run finishes");
        let analysis = ProgramAnalysis::new(&graph, &typed, AnalysisLimits::default());
        assert!(
            matches!(analysis.compilability(), Compilability::Compilable(_)),
            "the warning is about an accepted program"
        );
        verify(&analysis);
    }

    #[test]
    fn unchecked_functions_names_an_unreached_function_the_analysis_did_not_fully_check() {
        unchecked_of(
            "function g(): void { let l = [1i32]; }\n",
            "unchecked_functions_names_an_unreached_function_the_analysis_did_not_fully_check",
            |analysis| {
                let unchecked = analysis.unchecked_functions();
                assert_eq!(unchecked.len(), 1, "one application function is unchecked");
                let g = &unchecked[0];
                assert_eq!(g.name, Some("g"));
                assert!(
                    !g.implementation,
                    "a function declaration is not an implement body"
                );
                assert_eq!(g.site.span.bytes(), b"g");
                assert!(
                    matches!(g.reason, UncheckedReason::Construct(site) if site.span.bytes() == b"[1i32]"),
                    "the construct is named: {:?}",
                    g.reason
                );
            },
        );
    }

    #[test]
    fn unchecked_functions_skips_a_function_unchecked_only_through_its_callee() {
        unchecked_of(
            "function g(): void { let l = [1i32]; }\nfunction h(): void { g(); }\n",
            "unchecked_functions_skips_a_function_unchecked_only_through_its_callee",
            |analysis| {
                let unchecked = analysis.unchecked_functions();
                assert_eq!(unchecked.len(), 1, "only the callee is named");
                assert_eq!(unchecked[0].name, Some("g"));
            },
        );
    }

    #[test]
    fn unchecked_functions_names_a_whole_declaration_block_without_an_inner_site() {
        unchecked_of(
            include_str!("../../../../tests/cost/callable-once/second-invoke.rill"),
            "unchecked_functions_names_a_whole_declaration_block_without_an_inner_site",
            |analysis| {
                let unchecked = analysis.unchecked_functions();
                assert_eq!(unchecked.len(), 1, "only the blocked declaration is named");
                assert_eq!(unchecked[0].name, Some("invoke"));
                assert!(
                    matches!(unchecked[0].reason, UncheckedReason::Declaration),
                    "the whole declaration is the block: {:?}",
                    unchecked[0].reason
                );
            },
        );
    }

    #[test]
    fn unchecked_functions_lists_an_implement_body_and_a_marked_function_in_source_order() {
        unchecked_of(
            include_str!("../../../../tests/cost/list-contents/looped.rill"),
            "unchecked_functions_lists_an_implement_body_and_a_marked_function_in_source_order",
            |analysis| {
                let unchecked = analysis.unchecked_functions();
                assert_eq!(
                    unchecked.len(),
                    2,
                    "the implement body and the marked function"
                );
                assert_eq!(
                    unchecked[0].name,
                    Some("retain"),
                    "the implement body takes its family name from its signature"
                );
                assert!(unchecked[0].implementation, "it is an implement body");
                assert!(
                    matches!(unchecked[0].reason, UncheckedReason::Declaration),
                    "the whole declaration is the block: {:?}",
                    unchecked[0].reason
                );
                assert_eq!(unchecked[1].name, Some("looped"));
                assert!(!unchecked[1].implementation);
                assert!(
                    matches!(unchecked[1].reason, UncheckedReason::Cancellation),
                    "the cancellation mark has no inner site: {:?}",
                    unchecked[1].reason
                );
            },
        );
    }

    #[test]
    fn unchecked_functions_gives_a_dispose_body_no_frame_its_own_reason() {
        unchecked_of(
            "import std::core::dispose;\ntype R = { a: string };\nimplement dispose(value: R): void { let x = value.a; }\n",
            "unchecked_functions_gives_a_dispose_body_no_frame_its_own_reason",
            |analysis| {
                let unchecked = analysis.unchecked_functions();
                assert_eq!(
                    unchecked.len(),
                    1,
                    "the dispose body is the only one: {unchecked:?}"
                );
                assert_eq!(unchecked[0].name, Some("dispose"));
                assert!(unchecked[0].implementation);
                assert!(
                    matches!(unchecked[0].reason, UncheckedReason::DisposeWithoutFrame),
                    "the dispose reason: {:?}",
                    unchecked[0].reason
                );
            },
        );
    }

    #[test]
    fn unchecked_functions_skips_an_implement_body_an_active_disposer_frame_checked() {
        unchecked_of(
            "type R = { a: string };\nimplement dispose(value: R): void { let x = value.a; }\nfunction use(r: R): void { }\n",
            "unchecked_functions_skips_an_implement_body_an_active_disposer_frame_checked",
            |analysis| {
                let unchecked = analysis.unchecked_functions();
                assert!(
                    unchecked.is_empty(),
                    "the active disposer frame checked the whole body: {unchecked:?}"
                );
            },
        );
    }

    #[test]
    fn unchecked_functions_names_a_blocked_active_disposer_frame_at_its_construct() {
        unchecked_of(
            "type R = { a: string };\nimplement dispose(value: R): void { let l = [1i32]; let x = value.a; }\nfunction use(r: R): void { }\n",
            "unchecked_functions_names_a_blocked_active_disposer_frame_at_its_construct",
            |analysis| {
                let unchecked = analysis.unchecked_functions();
                assert_eq!(
                    unchecked.len(),
                    1,
                    "only the dispose body warns, at its frame's construct: {unchecked:?}"
                );
                assert_eq!(unchecked[0].name, Some("dispose"));
                assert!(unchecked[0].implementation);
                assert!(
                    matches!(unchecked[0].reason, UncheckedReason::Construct(site) if site.span.bytes() == b"[1i32]"),
                    "the frame's construct is named: {:?}",
                    unchecked[0].reason
                );
            },
        );
    }

    #[test]
    fn unchecked_functions_skips_a_dispose_body_unchecked_only_through_its_callee() {
        unchecked_of(
            "type R = { a: string };\nfunction helper(): void { let l = [1i32]; }\nimplement dispose(value: R): void { helper(); }\nfunction use(r: R): void { }\n",
            "unchecked_functions_skips_a_dispose_body_unchecked_only_through_its_callee",
            |analysis| {
                let unchecked = analysis.unchecked_functions();
                assert_eq!(
                    unchecked.len(),
                    1,
                    "only the blocked callee is named, not the dispose body that calls it: {unchecked:?}"
                );
                assert_eq!(unchecked[0].name, Some("helper"));
            },
        );
    }
}
