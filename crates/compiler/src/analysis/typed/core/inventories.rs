//! Closure of the pinned role and protection catalogues.
use super::*;
use crate::analysis::ordinary::{Compatibility, Placement, source};
use crate::loader::{DeclarationId, GraphId, Origin};
use crate::parser::NodeKind;

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::analysis::typed) struct InventoryCompleteness {
    pub providers: bool,
    pub protection: bool,
    pub protected_violation: bool,
}

/// Families eligible for ordinary source comparison in the installed capture.
/// This does not select a provider or clear a protected standard operation.
#[derive(Clone)]
pub(in crate::analysis) struct InstalledOrdinaryScope<'g> {
    context: GraphId,
    routine: Option<super::routine::RoutineRole<'g>>,
    output: Vec<&'g DeclarationId>,
}

struct Steps<'a, F>(&'a mut F);

impl<F: FnMut(usize) -> Work<()>> crate::loader::keyed::Meter for Steps<'_, F> {
    fn step(&mut self, n: usize) -> Result<(), ()> {
        (self.0)(n)
    }
}

impl<'g> InstalledOrdinaryScope<'g> {
    pub(in crate::analysis::typed) fn from_closed_roles(
        graph: &Graph,
        routine: Option<super::routine::RoutineRole<'g>>,
        output: &[(&'g DeclarationId, PrimitiveOperation)],
    ) -> Self {
        Self {
            context: graph.id(),
            routine,
            output: output.iter().map(|(family, _)| *family).collect(),
        }
    }

    pub(in crate::analysis) fn contains(
        &self,
        family: &DeclarationId,
        mut step: impl FnMut(usize) -> Work<()>,
    ) -> Work<bool> {
        if family.context != self.context || family.kind != DeclarationKind::Family {
            return Ok(false);
        }
        if family.module.origin == Origin::Application
            || self.routine.is_some_and(|role| &role.family.id == family)
        {
            return Ok(true);
        }
        if self.output.is_empty() {
            return Ok(false);
        }
        crate::loader::keyed::charge(&family.module, self.output.len(), &mut Steps(&mut step))?;
        Ok(self.output.contains(&family))
    }

    pub(in crate::analysis) fn routine(&self) -> Option<super::routine::RoutineRole<'g>> {
        self.routine
    }
}

pub(in crate::analysis::typed) fn check_inventories(
    inventory: &OrdinaryAnalysis<'_>,
    core: &InstalledCore<'_>,
    collections: &CollectionCore<'_>,
    ownership: &ownership::Report<'_>,
    collection_overlaps: &[CollectionOverlap<'_>],
    budget: &mut Budget,
    status: &mut InventoryCompleteness,
) -> Work<()> {
    let conversion_violation = core.conversions.protected_violation(budget)?;
    budget.step(core.primitives.protection.len())?;
    status.protected_violation = conversion_violation
        || !ownership.overlaps.is_empty()
        || !collection_overlaps.is_empty()
        || core
            .primitives
            .protection
            .iter()
            .any(|p| !p.overlaps.is_empty())
        || core
            .result
            .is_some_and(|r| r.constructor.is_some() && !r.constructor_protected);
    if pinned_scope(inventory.graph(), budget)? {
        let present = Present::of(inventory.graph(), budget)?;
        status.providers =
            providers_complete(inventory, core, collections, ownership, &present, budget)?;
        // Enumeration can finish with a violation. Keep it distinct from
        // a missing provider or an unresolved overlapping input region.
        status.protection =
            protection_complete(inventory, core, collections, ownership, &present, budget)?;
    }
    Ok(())
}

pub(super) fn pinned_scope(graph: &Graph, budget: &mut Budget) -> Work<bool> {
    budget.step(1)?;
    Ok(graph.installed_source_keys().is_some())
}

fn providers_complete(
    inventory: &OrdinaryAnalysis<'_>,
    core: &InstalledCore<'_>,
    collections: &CollectionCore<'_>,
    ownership: &ownership::Report<'_>,
    present: &Present,
    budget: &mut Budget,
) -> Work<bool> {
    if present.result && core.result.is_none() {
        return Ok(false);
    }
    Ok((!present.option || core.option_inspection.is_some())
        && (!present.result || core.result_inspection.is_some())
        && core.result.is_none_or(|result| {
            result.providers.is_some_and(|p| {
                p.renderers.iter().all(Option::is_some) && p.observers.iter().all(Option::is_some)
            })
        })
        && core.primitives.providers_complete(present, budget)?
        && collections.providers_complete(present, budget)?
        && ownership.providers_complete(budget)?
        && (!present.convert || core.conversions.providers_complete(budget)?)
        && written_providers(inventory, core, present, budget)?)
}

fn written_providers(
    inventory: &OrdinaryAnalysis<'_>,
    core: &InstalledCore<'_>,
    present: &Present,
    budget: &mut Budget,
) -> Work<bool> {
    // Closed operations and private bridge declarations are validated by their
    // owners above. These named operations are supplied by pinned Rill bodies.
    // A module that is not in the graph supplies none.
    for (key, names) in [
        (
            "option.rill",
            ["asRef", "asMut", "map", "andThen"].as_slice(),
        ),
        (
            "result.rill",
            &[
                "Ok",
                "formatError",
                "value",
                "intoValue",
                "ok",
                "err",
                "map",
                "mapErr",
                "andThen",
            ],
        ),
        ("error.rill", &["error", "formatLocation", "formatCause"]),
    ] {
        let Some(module) = pinned_module(inventory.graph(), key, budget)? else {
            continue;
        };
        for name in names {
            let Some(decl) = export(
                inventory.graph(),
                module,
                Namespace::ValueFunction,
                name,
                budget,
            )?
            else {
                return Ok(false);
            };
            budget.step(2)?;
            if decl.id.kind != DeclarationKind::Function
                || inventory.declaration_unusable(&decl.id)
                || !has_body(module, decl, budget)?
            {
                return Ok(false);
            }
        }
    }
    // Counts refer only to the exact pinned source bodies for each canonical
    // family. Client registrations cannot substitute for a missing body.
    let result = core.result;
    for (family, required, sources) in [
        (
            core.show,
            present.format,
            [
                ("format.rill", Primitive::ALL.len() + 2),
                ("result.rill", 1),
                ("error.rill", 1),
            ]
            .as_slice(),
        ),
        (
            core.primitives.equality,
            present.compare,
            &[
                ("compare.rill", Primitive::ALL.len() - 1),
                ("number.rill", 2),
                ("char.rill", 1),
            ],
        ),
        (
            result.and_then(|result| result.display),
            present.result,
            &[
                ("error.rill", Primitive::ALL.len() + 1),
                ("number.rill", 2),
                ("char.rill", 1),
                ("string.rill", 1),
            ],
        ),
        (
            result.and_then(|result| result.origin),
            present.result,
            &[("result.rill", 1), ("error.rill", 1)],
        ),
        (
            result.and_then(|result| result.observe_cause),
            present.result,
            &[("result.rill", 1), ("error.rill", 1)],
        ),
    ] {
        let Some(family) = family.and_then(|family| inventory.captured_family(&family.id)) else {
            if required {
                return Ok(false);
            }
            continue;
        };
        for &(key, required) in sources {
            let Some(module) = pinned_module(inventory.graph(), key, budget)? else {
                continue;
            };
            let mut found = 0;
            for body in &family.implementations {
                budget.step(1)?;
                let decl = body.header.declaration;
                if decl.id.module == module.key
                    && body.compatibility == Compatibility::Compatible
                    && body.placement != Placement::OutsideOwners
                    && !body.alternatives.is_empty()
                    && !module.syntax.nodes[body.source.body_node]
                        .children
                        .is_empty()
                {
                    found += 1;
                }
            }
            if found != required {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn has_body(module: &Module, declaration: &Declaration, budget: &mut Budget) -> Work<bool> {
    let children = &module.syntax.nodes[declaration.node].children;
    budget.step(children.len())?;
    Ok(children.iter().any(|&child| {
        let node = &module.syntax.nodes[child];
        node.kind == NodeKind::Block && !node.children.is_empty()
    }))
}

fn protection_complete(
    inventory: &OrdinaryAnalysis<'_>,
    core: &InstalledCore<'_>,
    collections: &CollectionCore<'_>,
    ownership: &ownership::Report<'_>,
    present: &Present,
    budget: &mut Budget,
) -> Work<bool> {
    if present.result
        && !core.result.is_some_and(|result| {
            result.constructor.is_some()
                && result.providers.is_some()
                && result.display_protection.is_some()
        })
    {
        return Ok(false);
    }
    if !(core.primitives.protection_complete(budget)?
        && collections.protection_complete(present, budget)?
        && ownership.protection_complete(budget)?
        && (!present.convert || core.conversions.protection_complete(budget)?))
    {
        return Ok(false);
    }
    // The owning catalogues assign no protected action to show, eq, display
    // or the ordinary error observers. Resolve their captured families before
    // closing that scoped absence. This does not clear any other family or
    // replace ordinary selection and evidence checking at a call.
    for (family, required) in [
        (core.show, present.format),
        (core.primitives.equality, present.compare),
        (core.result.and_then(|result| result.origin), present.result),
        (
            core.result.and_then(|result| result.observe_cause),
            present.result,
        ),
    ] {
        let Some(family) = family else {
            if required {
                return Ok(false);
            }
            continue;
        };
        if source::admitted_family(inventory, &family.id, budget)?.is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}
