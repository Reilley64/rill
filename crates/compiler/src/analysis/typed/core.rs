use super::*;
use crate::analysis::scalars::BodyOwner;
use crate::analysis::{
    Binder, Declaration, DeclarationFacts, DeclarationShape, Payload, Type, TypeTerm,
};
use crate::loader::keyed::{DeclarationTable, compare_declarations};
use crate::loader::{DeclarationKind, Module, Namespace, OptionalStandard, Target};

mod inventories;
mod result;
pub(super) mod routine;
mod scalar;
pub(in crate::analysis) use inventories::InstalledOrdinaryScope;
pub(super) use inventories::{InventoryCompleteness, check_inventories};
pub(super) use result::check_result;
pub use result::{
    DisplayProtection, ErrorBridge, ErrorOperation, ErrorProviders, ErrorRepresentation, ResultRole,
};
pub(in crate::analysis) use scalar::PrimitiveCore;
pub(super) use scalar::check_show;
pub use scalar::{
    PrimitiveBinding, PrimitiveCoverage, PrimitiveOverlap, PrimitiveProtection, PrimitiveProvider,
    PrimitiveRole,
};

#[derive(Clone, Copy, Debug)]
pub struct OptionRole<'g> {
    pub declaration: &'g Declaration,
    pub some: &'g Declaration,
    pub none: &'g Declaration,
}

#[derive(Debug, Default)]
pub(super) struct InstalledCore<'g> {
    pub(super) option: Option<OptionRole<'g>>,
    pub(super) option_inspection: Option<&'g Declaration>,
    pub(super) result: Option<ResultRole<'g>>,
    pub(super) result_inspection: Option<&'g Declaration>,
    pub(super) show: Option<&'g Declaration>,
    pub(super) primitives: PrimitiveCore<'g>,
    pub(super) conversions: numeric::ConversionCore<'g>,
}

impl InstalledCore<'_> {
    pub(super) fn publishes_nothing_at_limit(&self) -> bool {
        let Self {
            primitives,
            conversions,
            option: _option,
            option_inspection: _option_inspection,
            result: _result,
            result_inspection: _result_inspection,
            show: _show,
        } = self;
        primitives.publishes_nothing_at_limit() && conversions.publishes_nothing_at_limit()
    }
}

pub(super) fn roles_complete(
    inventory: &OrdinaryAnalysis<'_>,
    core: &InstalledCore<'_>,
    collections: &CollectionCore<'_>,
    ownership: &ownership::Report<'_>,
    budget: &mut Budget,
) -> Work<bool> {
    let graph = inventory.graph();
    let (Some(copy), Some(dispose)) = (core.primitives.copy, core.primitives.dispose) else {
        return Ok(false);
    };
    if !inventories::pinned_scope(graph, budget)? {
        return Ok(false);
    }
    let present = Present::of(graph, budget)?;
    if present.option && core.option.is_none()
        || present.collection && collections.list.is_none()
        || present.format && core.show.is_none()
        || present.compare && core.primitives.equality.is_none()
        || present.result && core.result.is_none()
        || present.convert && !core.conversions.roles_complete()
        || !ownership.roles_complete()
        || collections.protection_missing(&present)
    {
        return Ok(false);
    }
    let result = core.result;
    if let Some(result) = result
        && (result.constructor.is_none()
            || result.display.is_none()
            || result.origin.is_none()
            || result.observe_cause.is_none())
    {
        return Ok(false);
    }
    let Some(facade) = pinned_module(graph, "std.rill", budget)? else {
        return Ok(true);
    };
    use Namespace::{TypeModule, ValueFunction};
    let expected = [
        Some(("copy", ValueFunction, copy)),
        Some(("dispose", ValueFunction, dispose)),
        collections
            .list
            .map(|list| ("List", TypeModule, list.declaration)),
        core.option
            .map(|option| ("Option", TypeModule, option.declaration)),
        result.map(|result| ("Result", TypeModule, result.declaration)),
        result.map(|result| ("Err", TypeModule, result.wrapper)),
        result.and_then(|result| Some(("Err", ValueFunction, result.constructor?))),
        result.map(|result| ("Error", TypeModule, result.default_error)),
    ];
    for (name, ns, expected) in expected.into_iter().flatten() {
        for binding in graph.bindings() {
            budget.step(1)?;
            if binding.module == facade.key
                && binding.name == name
                && binding.namespace == ns
                && binding.public
                && !matches!(&binding.target, Target::Declaration(id) if *id == expected.id)
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Present {
    pub option: bool,
    pub result: bool,
    pub collection: bool,
    pub iter: bool,
    pub format: bool,
    pub compare: bool,
    pub convert: bool,
}

impl Present {
    pub(super) fn of(graph: &Graph, budget: &mut Budget) -> Work<Self> {
        budget.step(graph.modules().len())?;
        let mut present = Self::default();
        for module in graph.modules() {
            if !graph.is_pinned_standard_source(module) {
                continue;
            }
            match module.key.path.as_str() {
                "option.rill" => present.option = true,
                "result.rill" => present.result = true,
                "collection.rill" => present.collection = true,
                "iter.rill" => present.iter = true,
                "format.rill" => present.format = true,
                "compare.rill" => present.compare = true,
                "convert.rill" => present.convert = true,
                _ => (),
            }
        }
        Ok(present)
    }
}

pub(super) fn export<'g>(
    graph: &'g Graph,
    module: &'g Module,
    namespace: Namespace,
    name: &str,
    budget: &mut Budget,
) -> Work<Option<&'g Declaration>> {
    for binding in graph.bindings() {
        budget.step(1)?;
        if binding.module == module.key
            && binding.namespace == namespace
            && binding.name == name
            && binding.public
            && let Target::Declaration(id) = &binding.target
        {
            for declaration in &module.declarations {
                budget.step(1)?;
                if declaration.id == *id && declaration.public {
                    return Ok(Some(declaration));
                }
            }
        }
    }
    Ok(None)
}

pub(super) fn unconditional_declaration<'a, 'g>(
    inventory: &'a OrdinaryAnalysis<'g>,
    declaration: &Declaration,
    budget: &mut Budget,
) -> Work<Option<&'a DeclarationFacts<'g>>> {
    budget.step(1)?;
    let Some(facts) = inventory.type_facts().declarations.get(&declaration.id) else {
        return Ok(None);
    };
    budget.step(1)?;
    if inventory.declaration_unusable(&declaration.id) {
        return Ok(None);
    }
    budget.step(1)?;
    let plain = inventory
        .headers()
        .get(&declaration.id)
        .is_some_and(|header| header.defaults.is_empty() && header.requirements.is_empty());
    Ok(plain.then_some(facts))
}

pub(super) fn check_roles<'g>(
    inventory: &OrdinaryAnalysis<'g>,
    budget: &mut Budget,
) -> Work<Option<OptionRole<'g>>> {
    let graph = inventory.graph();
    let Some(module) = pinned_module(graph, "option.rill", budget)? else {
        return Ok(None);
    };
    let Some(option) = export(graph, module, Namespace::TypeModule, "Option", budget)? else {
        return Ok(None);
    };
    let Some(facts) = unconditional_declaration(inventory, option, budget)? else {
        return Ok(None);
    };
    let (DeclarationShape::Enum { variants }, [parameter]) =
        (&facts.shape, facts.binders.as_slice())
    else {
        return Ok(None);
    };
    let [some, none] = variants.as_slice() else {
        return Ok(None);
    };
    let Payload::Tuple(payload) = &some.payload else {
        return Ok(None);
    };
    let [element] = payload.as_slice() else {
        return Ok(None);
    };
    if some.declaration.name.as_deref() != Some("Some")
        || none.declaration.name.as_deref() != Some("None")
        || !binder_is(element, parameter)
        || !matches!(none.payload, Payload::Unit)
    {
        return Ok(None);
    }
    budget.reserve(1)?;
    Ok(Some(OptionRole {
        declaration: option,
        some: some.declaration,
        none: none.declaration,
    }))
}

#[expect(
    clippy::disallowed_methods,
    reason = "the debug order check must match the derived order across modules"
)]
pub(super) fn in_derived_order<V>(table: &DeclarationTable<'_, V>) -> bool {
    table
        .keys()
        .is_sorted_by(|a, b| compare_declarations(a, b).is_le())
}

pub(super) fn pinned_module<'g>(
    graph: &'g Graph,
    path: &str,
    budget: &mut Budget,
) -> Work<Option<&'g Module>> {
    for module in graph.modules() {
        budget.step(1)?;
        if module.key.path == path && graph.is_pinned_standard_source(module) {
            return Ok(Some(module));
        }
    }
    Ok(None)
}

pub(super) fn optional_module<'g>(
    graph: &'g Graph,
    which: OptionalStandard,
    budget: &mut Budget,
) -> Work<Option<&'g Module>> {
    budget.step(1)?;
    Ok(graph
        .optional_standard(which)
        .filter(|module| graph.is_pinned_standard_source(module)))
}

fn binder_is(term: &Type<'_>, binder: &Binder<'_>) -> bool {
    matches!(term.as_ref(), TypeTerm::Parameter { declaration, position }
        if **declaration == binder.declaration.id && *position == binder.position)
}

pub(super) fn parameter_is(term: &Type<'_>, binder: &Declaration) -> bool {
    matches!(term.as_ref(), TypeTerm::Parameter { declaration, position: 0 } if **declaration == binder.id)
}

pub(super) fn check_providers<'g>(
    inventory: &OrdinaryAnalysis<'g>,
    bodies: &GenericReport<'g>,
    budget: &mut Budget,
    admitted: &mut InstalledCore<'g>,
) -> Work<()> {
    if let Some(role) = admitted.option {
        admitted.option_inspection =
            checked_inspection(inventory, bodies, budget, role.declaration, "isSome", 1)?;
    }
    if let Some(role) = admitted.result {
        admitted.result_inspection =
            checked_inspection(inventory, bodies, budget, role.declaration, "isOk", 2)?;
    }
    Ok(())
}

fn checked_inspection<'g>(
    inventory: &OrdinaryAnalysis<'g>,
    bodies: &GenericReport<'g>,
    budget: &mut Budget,
    container: &'g Declaration,
    name: &str,
    binder_count: usize,
) -> Work<Option<&'g Declaration>> {
    let graph = inventory.graph();
    let module = pinned_module(graph, &container.id.module.path, budget)?
        .expect("admitted inspection roles use pinned source");
    let Some(inspection) = export(graph, module, Namespace::ValueFunction, name, budget)? else {
        return Ok(None);
    };
    if inspection.id.kind != DeclarationKind::Function {
        return Ok(None);
    }
    let Some(signature) = unconditional_declaration(inventory, inspection, budget)? else {
        return Ok(None);
    };
    let DeclarationShape::Function { parameters, result } = &signature.shape else {
        return Ok(None);
    };
    let [input] = parameters.as_slice() else {
        return Ok(None);
    };
    let TypeTerm::Reference {
        mutable: false,
        referent,
    } = input.ty.as_ref()
    else {
        return Ok(None);
    };
    let TypeTerm::Nominal {
        declaration,
        arguments,
    } = referent.as_ref()
    else {
        return Ok(None);
    };
    if **declaration != container.id
        || signature.binders.len() != binder_count
        || arguments.len() != binder_count
        || !arguments
            .iter()
            .zip(&signature.binders)
            .all(|(arg, binder)| binder_is(arg, binder))
        || !matches!(result.as_ref(), TypeTerm::Primitive(p) if p.name() == "bool")
    {
        return Ok(None);
    }
    if let Some(checked) =
        bodies.checked_body(module, BodyOwner::Declaration(&inspection.id), budget)?
        && checked.flow.returns
        && !checked.flow.normal
    {
        budget.reserve(1)?;
        return Ok(Some(inspection));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::installed_probe;
    use crate::loader::{Limits, Prelude, Request, Selector, load};
    use std::{collections::BTreeMap, fs};

    #[test]
    fn closed_option_headers_cannot_add_defaults_or_requirements() {
        let root = std::env::temp_dir().join(format!("rill-option-header-{}", std::process::id()));
        let app = root.join("app");
        let standard = root.join("std");
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(&standard).unwrap();
        let entry = app.join("main.rill");
        fs::write(
            &entry,
            "
            enum Plain<T> { Some(T), None }
            enum Defaulted<T = bool> { Some(T), None }
            function inspect<T>(value: &Plain<T>): bool { return true; }
            function conditional<T>(value: &Plain<T>): bool where shareable(T) { return true; }
        ",
        )
        .unwrap();
        fs::write(
            standard.join("core.rill"),
            "export function copy<T>(value: &T): T; export function dispose<T>(value: T): void;",
        )
        .unwrap();
        let selector = |name: &str| Selector {
            module: "core.rill".into(),
            name: name.into(),
        };
        let loaded = load(Request {
            entry,
            standard_root: standard,
            prelude: Prelude {
                copy: selector("copy"),
                dispose: selector("dispose"),
            },
            target: env!("RILL_ANALYSIS_TARGET").into(),
            options: BTreeMap::new(),
            test_mode: false,
            limits: Limits::default(),
        });
        fs::remove_dir_all(&root).unwrap();
        let graph = loaded.unwrap();
        let limits = AnalysisLimits::default();
        let inventory = analyze_typed_inventory(&graph, limits);
        let mut budget = Budget {
            limits,
            statistics: inventory.statistics(),
        };
        let app = graph
            .modules()
            .iter()
            .find(|module| module.key.path == "main.rill")
            .unwrap();
        for (name, plain) in [
            ("Plain", true),
            ("Defaulted", false),
            ("inspect", true),
            ("conditional", false),
        ] {
            let declaration = app
                .declarations
                .iter()
                .find(|d| d.name.as_deref() == Some(name))
                .unwrap();
            assert!(
                inventory
                    .type_facts()
                    .declarations
                    .contains_key(&declaration.id)
            );
            assert_eq!(
                unconditional_declaration(&inventory, declaration, &mut budget)
                    .unwrap()
                    .is_some(),
                plain,
                "{name}"
            );
        }
    }

    #[test]
    fn one_optional_lookup_costs_one_step_whether_the_module_is_present_or_absent() {
        const WHICH: [OptionalStandard; 7] = [
            OptionalStandard::Routine,
            OptionalStandard::Env,
            OptionalStandard::Output,
            OptionalStandard::String,
            OptionalStandard::Core,
            OptionalStandard::Compare,
            OptionalStandard::Format,
        ];
        let Some(root) = installed_probe::probe_root() else {
            return installed_probe::installed_probe(
                module_path!(),
                "one_optional_lookup_costs_one_step_whether_the_module_is_present_or_absent",
                "",
            );
        };
        let (mut present, mut absent) = (0, 0);
        for source in [
            "",
            "import std::log;\n",
            "import std::convert::into;\n",
            "import std::routine::join;\n",
            "import std::env::args;\n",
        ] {
            fs::write(root.join("main.rill"), source).unwrap();
            for test_mode in [false, true] {
                let graph = crate::loader::load_installed(crate::loader::InstalledRequest {
                    entry: root.join("main.rill"),
                    target: env!("RILL_ANALYSIS_TARGET").into(),
                    options: BTreeMap::new(),
                    test_mode,
                    limits: Limits::default(),
                })
                .unwrap();
                for which in WHICH {
                    let mut budget = Budget {
                        limits: AnalysisLimits::default(),
                        statistics: Default::default(),
                    };
                    let found = optional_module(&graph, which, &mut budget).unwrap();
                    assert_eq!(
                        budget.statistics.work, 1,
                        "{source:?} test_mode {test_mode} {which:?}"
                    );
                    assert_eq!(budget.statistics.entries, 0);
                    if found.is_some() {
                        present += 1;
                    } else {
                        absent += 1;
                    }
                }
            }
        }
        assert!(present > 0 && absent > 0, "{present} {absent}");
    }
}
