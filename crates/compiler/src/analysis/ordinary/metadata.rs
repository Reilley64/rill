use super::*;
use crate::analysis::typed::{ImplementationRoute, PrimitiveOperation};
use std::cell::Cell;

#[derive(Debug)]
pub struct DefaultMetadata<'g> {
    pub binder: &'g DeclarationId,
    pub node: NodeId,
    pub span: &'g Span,
    pub ty: Option<Type<'g>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequirementTarget<'g> {
    Family(&'g DeclarationId),
    Predicate(&'g Intrinsic),
}

#[derive(Debug)]
pub struct RequirementMetadata<'g> {
    pub node: NodeId,
    pub span: &'g Span,
    pub target: Option<RequirementTarget<'g>>,
    pub routes: Vec<&'g Binding>,
    pub arguments: Vec<Option<Type<'g>>>,
}

#[derive(Debug, Default)]
pub struct HeaderMetadata<'g> {
    pub defaults: Vec<DefaultMetadata<'g>>,
    pub requirements: Vec<RequirementMetadata<'g>>,
    type_metadata: PartialFacts<'g>,
    route: Cell<Option<ImplementationRoute>>,
    output: Cell<Option<PrimitiveOperation>>,
}

impl<'g> HeaderMetadata<'g> {
    pub(in crate::analysis) fn publishes_nothing_at_limit(&self) -> bool {
        let Self {
            type_metadata,
            defaults: _defaults,
            requirements: _requirements,
            route: _route,
            output: _output,
        } = self;
        type_metadata.publishes_nothing_at_limit()
    }

    pub(in crate::analysis) fn stamp_route(&self, route: ImplementationRoute) {
        let held = self.route.get();
        debug_assert!(
            held.is_none_or(|held| held == route),
            "a header holds one route: {held:?} then {route:?}"
        );
        self.route
            .set(Some(ImplementationRoute::stamped(held, route)));
    }

    pub(in crate::analysis) fn stamp_output(&self, operation: PrimitiveOperation) {
        let held = self.output.get();
        debug_assert!(
            held.is_none_or(|held| held == operation),
            "a header holds one output operation: {held:?} then {operation:?}"
        );
        self.output.set(Some(operation));
    }

    pub(in crate::analysis) fn route(&self) -> Option<ImplementationRoute> {
        self.route.get()
    }

    pub(in crate::analysis) fn output(&self) -> Option<PrimitiveOperation> {
        self.output.get()
    }

    pub(in crate::analysis) fn withhold_findings(&mut self) {
        self.type_metadata.withhold_findings();
    }

    pub fn type_metadata(&self) -> &PartialFacts<'g> {
        &self.type_metadata
    }
}

pub(in crate::analysis) type Headers<'g> = DeclarationTable<'g, HeaderMetadata<'g>>;

pub(in crate::analysis) fn capture<'g>(
    headers: &mut Headers<'g>,
    analyzer: &mut Analyzer<'g>,
    module: &'g Module,
    owner: &'g Declaration,
    signature: NodeId,
    binders: &[Binder<'g>],
) -> Work<()> {
    analyzer.reserve(1)?;
    let mut metadata = HeaderMetadata::default();
    let findings = std::mem::take(&mut analyzer.facts.findings);
    let obligations = std::mem::take(&mut analyzer.facts.obligations);
    let result = capture_written(&mut metadata, analyzer, module, signature, binders);
    metadata.type_metadata.findings = std::mem::replace(&mut analyzer.facts.findings, findings);
    metadata.type_metadata.obligations =
        std::mem::replace(&mut analyzer.facts.obligations, obligations);
    headers.insert(&owner.id, metadata);
    result
}

fn capture_written<'g>(
    metadata: &mut HeaderMetadata<'g>,
    analyzer: &mut Analyzer<'g>,
    module: &'g Module,
    signature: NodeId,
    binders: &[Binder<'g>],
) -> Work<()> {
    let nodes = &module.syntax.nodes;
    for binder in binders {
        analyzer.step(1)?;
        if let Some(&node) = nodes[binder.declaration.node].children.get(1) {
            let ty = analyzer.ty(module, node, &binders[..binder.position], 1)?;
            analyzer.reserve(1)?;
            metadata.defaults.push(DefaultMetadata {
                binder: &binder.declaration.id,
                node,
                span: &nodes[node].span,
                ty,
            });
        }
    }
    for &child in &nodes[signature].children {
        analyzer.step(1)?;
        if nodes[child].kind != NodeKind::Requirements {
            continue;
        }
        for &node in &nodes[child].children {
            analyzer.reserve(1)?;
            let [path, args @ ..] = nodes[node].children.as_slice() else {
                unreachable!()
            };
            let mut routes = Vec::new();
            let target = requirement_target(analyzer, module, *path, &mut routes)?;
            analyzer.reserve(args.len())?;
            let mut arguments = Vec::with_capacity(args.len());
            for &arg in args {
                arguments.push(analyzer.ty(module, arg, binders, 1)?);
            }
            metadata.requirements.push(RequirementMetadata {
                node,
                span: &nodes[node].span,
                target,
                routes,
                arguments,
            });
        }
    }
    Ok(())
}

fn requirement_target<'g>(
    analyzer: &mut Analyzer<'g>,
    module: &'g Module,
    path: NodeId,
    routes: &mut Vec<&'g Binding>,
) -> Work<Option<RequirementTarget<'g>>> {
    let nodes = &module.syntax.nodes;
    let mut at = &module.key;
    let segments = &nodes[path].children;
    for (i, &segment) in segments.iter().enumerate() {
        analyzer.step(1)?;
        let terminal = i + 1 == segments.len();
        let namespace = if terminal {
            Namespace::ValueFunction
        } else {
            Namespace::TypeModule
        };
        let name = std::str::from_utf8(nodes[segment].span.bytes()).unwrap();
        let Some(binding) = analyzer.namespace_binding(at, namespace, name)? else {
            if i == 0 && terminal {
                let prelude = analyzer.graph.prelude();
                let family = match name {
                    "copy" => Some(&prelude.copy),
                    "dispose" => Some(&prelude.dispose),
                    _ => None,
                };
                if let Some(family) = family {
                    return Ok(Some(RequirementTarget::Family(family)));
                }
                for intrinsic in &prelude.intrinsics {
                    analyzer.step(1)?;
                    if intrinsic.namespace() == namespace && intrinsic.name() == name {
                        return Ok(Some(RequirementTarget::Predicate(intrinsic)));
                    }
                }
            }
            return Ok(None);
        };
        if i != 0 && !binding.public {
            return Ok(None);
        }
        analyzer.reserve(1)?;
        routes.push(binding);
        match &binding.target {
            Target::Declaration(id) if terminal && id.kind == DeclarationKind::Family => {
                return Ok(Some(RequirementTarget::Family(id)));
            }
            Target::Module(key) if !terminal => at = key,
            _ => return Ok(None),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_written_again_with_the_same_value_is_one_stamp() {
        let header = HeaderMetadata::default();
        header.stamp_route(ImplementationRoute::Scalar);
        header.stamp_route(ImplementationRoute::Scalar);
        header.stamp_output(PrimitiveOperation::WriteLine);
        header.stamp_output(PrimitiveOperation::WriteLine);
        assert_eq!(header.route(), Some(ImplementationRoute::Scalar));
        assert_eq!(header.output(), Some(PrimitiveOperation::WriteLine));
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "a header holds one route")]
    fn a_second_route_that_differs_panics_in_debug() {
        let header = HeaderMetadata::default();
        header.stamp_route(ImplementationRoute::Scalar);
        header.stamp_route(ImplementationRoute::Collection);
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "a header holds one route")]
    fn a_second_route_of_equal_rank_that_differs_panics_in_debug() {
        let header = HeaderMetadata::default();
        header.stamp_route(ImplementationRoute::Scalar);
        header.stamp_route(ImplementationRoute::Equality);
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "a header holds one output operation")]
    fn a_second_output_operation_that_differs_panics_in_debug() {
        let header = HeaderMetadata::default();
        header.stamp_output(PrimitiveOperation::WriteLine);
        header.stamp_output(PrimitiveOperation::Panic);
    }
}
