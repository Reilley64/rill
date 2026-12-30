use super::*;
use crate::analysis::scalars::data::Constructor;

struct Seed<'a, 'g> {
    root: Root<'g>,
    origin: NodeId,
    path: Vec<ResultComponent<'g>>,
    substitution: Option<&'a Substitutions<'a, 'g>>,
    borrows: bool,
    aliased: bool,
}

struct Arguments<'a, 'g> {
    nominal: &'g DeclarationId,
    binders: &'a [Binder<'g>],
    types: &'a [Type<'g>],
    outer: Option<&'a Arguments<'a, 'g>>,
}

pub(super) enum TypeAt<'t, 'g> {
    Scrutinee(Option<&'t Type<'g>>),
    Child {
        parent: &'t TypeAt<'t, 'g>,
        through_alias: bool,
        tag: &'t Constructor<'g>,
        index: usize,
    },
}

struct Step<'t, 'g> {
    through_alias: bool,
    tag: &'t Constructor<'g>,
    index: usize,
}

pub(super) fn text_option(ty: &Type<'_>, option: &DeclarationId) -> bool {
    matches!(ty.as_ref(), TypeTerm::Nominal { declaration, arguments }
        if std::ptr::eq(*declaration, option)
            && matches!(arguments.as_slice(), [payload]
                if matches!(payload.as_ref(), TypeTerm::Primitive(p) if p.name() == "string")))
}

impl<'a, 'g> Check<'a, 'g> {
    pub(super) fn text_option_list(&self, ty: &Type<'g>) -> bool {
        let (Some(option), Some(list)) = (self.core.option, self.core.collections.list) else {
            return false;
        };
        matches!(ty.as_ref(), TypeTerm::Nominal { declaration, arguments }
            if std::ptr::eq(*declaration, &list.declaration.id)
                && matches!(arguments.as_slice(), [element] if text_option(element, option.declaration)))
            && self.core.collections.representations().next().is_some()
    }

    pub(super) fn seed_parameter(
        &mut self,
        mut states: Alternatives<'g>,
        parameter: &MemberType<'g>,
        checked: bool,
    ) -> Work<Alternatives<'g>> {
        let id = &parameter.declaration.id;
        if checked && self.text_option_list(&parameter.ty) {
            self.depth(1)?;
            for state in &mut states {
                state.add_option_list(id, self.budget)?;
            }
            return Ok(states);
        }
        self.seed(
            states,
            Root::Local(id),
            parameter.declaration.node,
            &parameter.ty,
        )
    }

    pub(super) fn seed(
        &mut self,
        states: Alternatives<'g>,
        root: Root<'g>,
        origin: NodeId,
        ty: &Type<'g>,
    ) -> Work<Alternatives<'g>> {
        let mut aliased = false;
        for state in &states {
            aliased |= !state.aliases_under(root, &[], self.budget)?.is_empty();
        }
        self.shape(
            states,
            ty,
            None,
            &mut Seed {
                root,
                origin,
                path: Vec::new(),
                substitution: self.substitution,
                aliased,
                borrows: false,
            },
            1,
        )
    }

    pub(super) fn plain_at(
        &mut self,
        mut at: &TypeAt<'_, 'g>,
        site: NodeId,
        depth: usize,
    ) -> Work<bool> {
        let mut steps = Vec::new();
        let ty = loop {
            self.budget.step(1)?;
            match *at {
                TypeAt::Scrutinee(ty) => break ty,
                TypeAt::Child {
                    parent,
                    through_alias,
                    tag,
                    index,
                } => {
                    self.budget.reserve(1)?;
                    steps.push(Step {
                        through_alias,
                        tag,
                        index,
                    });
                    at = parent;
                }
            }
        };
        match ty {
            Some(ty) => self.plain_below((ty, None, self.substitution), &steps, site, depth),
            None => Ok(false),
        }
    }

    fn plain_below(
        &mut self,
        (mut ty, mut env, mut substitution): (
            &Type<'g>,
            Option<&Arguments<'_, 'g>>,
            Option<&Substitutions<'_, 'g>>,
        ),
        steps: &[Step<'_, 'g>],
        site: NodeId,
        depth: usize,
    ) -> Work<bool> {
        self.depth(depth)?;
        let mut peel = steps.last().is_some_and(|step| step.through_alias);
        loop {
            self.budget.step(1)?;
            match ty.as_ref() {
                TypeTerm::Variant { parent, .. } => ty = parent,
                TypeTerm::Reference { referent, .. } if peel => {
                    ty = referent;
                    peel = false;
                }
                TypeTerm::Parameter {
                    declaration,
                    position,
                } => {
                    let mut frame = env;
                    let mut found = false;
                    while let Some(arguments) = frame {
                        self.budget.step(1)?;
                        if arguments
                            .binders
                            .get(*position)
                            .is_some_and(|b| b.declaration.id == **declaration)
                        {
                            ty = &arguments.types[*position];
                            env = arguments.outer;
                            found = true;
                            break;
                        }
                        frame = arguments.outer;
                    }
                    if found {
                        continue;
                    }
                    let mut frame = substitution;
                    while let Some(arguments) = frame {
                        self.budget.step(1)?;
                        if let Some(argument) = arguments.arguments.get(*position)
                            && argument.binder == *declaration
                            && argument.position == *position
                        {
                            ty = &argument.argument;
                            substitution = arguments.outer;
                            found = true;
                            break;
                        }
                        frame = arguments.outer;
                    }
                    if !found {
                        break;
                    }
                }
                _ => break,
            }
        }
        let Some((step, rest)) = steps.split_last() else {
            let probe = self.singleton(Residence::default())?;
            let mut seed = Seed {
                root: Root::Temporary(site),
                origin: site,
                path: Vec::new(),
                substitution,
                borrows: false,
                aliased: false,
            };
            let states = self.shape(probe, ty, env, &mut seed, depth + 1)?;
            return Ok(!seed.borrows && matches!(states.as_slice(), [state] if state.facts() == 0));
        };
        match (ty.as_ref(), step.tag) {
            (TypeTerm::Tuple(types), Constructor::Tuple(_)) => match types.get(step.index) {
                Some(ty) => self.plain_below((ty, env, substitution), rest, site, depth + 1),
                None => Ok(false),
            },
            (
                TypeTerm::Nominal {
                    declaration,
                    arguments,
                },
                tag,
            ) => {
                let declarations = &self.inventory.type_facts().declarations;
                let Some(facts) = declarations.get(declaration) else {
                    return Ok(false);
                };
                let child = match (&facts.shape, tag) {
                    (DeclarationShape::Record { fields }, Constructor::Record(_)) => {
                        fields.get(step.index).map(|field| &field.ty)
                    }
                    (DeclarationShape::Enum { variants }, Constructor::Variant(tag)) => {
                        self.budget.step(variants.len())?;
                        variants
                            .iter()
                            .find(|variant| &variant.declaration.id == *tag)
                            .and_then(|variant| match &variant.payload {
                                Payload::Unit => None,
                                Payload::Record(fields) => {
                                    fields.get(step.index).map(|field| &field.ty)
                                }
                                Payload::Tuple(types) => types.get(step.index),
                            })
                    }
                    _ => None,
                };
                let env = Arguments {
                    nominal: declaration,
                    binders: &facts.binders,
                    types: arguments,
                    outer: env,
                };
                match child {
                    Some(ty) => {
                        self.plain_below((ty, Some(&env), substitution), rest, site, depth + 1)
                    }
                    None => Ok(false),
                }
            }
            _ => Ok(false),
        }
    }

    fn opaque_elements(
        &mut self,
        states: Alternatives<'g>,
        element: &Type<'g>,
        env: Option<&Arguments<'_, 'g>>,
        seed: &mut Seed<'_, 'g>,
        depth: usize,
    ) -> Work<Alternatives<'g>> {
        let probe = self.singleton(Residence::default())?;
        for state in self.shape(probe, element, env, seed, depth + 1)? {
            if state.may_owe_result(self.budget)? {
                return self.unknown_shape(states, seed);
            }
        }
        Ok(states)
    }

    fn shape(
        &mut self,
        mut states: Alternatives<'g>,
        ty: &Type<'g>,
        env: Option<&Arguments<'_, 'g>>,
        seed: &mut Seed<'_, 'g>,
        depth: usize,
    ) -> Work<Alternatives<'g>> {
        self.depth(depth)?;
        if states.is_empty() {
            return Ok(states);
        }
        let (ty, selected) = match ty.as_ref() {
            TypeTerm::Variant {
                parent,
                declaration,
            } => (parent, Some(*declaration)),
            _ => (ty, None),
        };
        match ty.as_ref() {
            TypeTerm::Primitive(p) if p.name() == "never" => return Ok(Vec::new()),
            TypeTerm::Primitive(_) => return Ok(states),
            TypeTerm::Reference { .. } => {
                seed.borrows = true;
                return Ok(states);
            }
            TypeTerm::Parameter {
                declaration,
                position,
            } => {
                let mut frame = env;
                while let Some(arguments) = frame {
                    self.budget.step(1)?;
                    if arguments
                        .binders
                        .get(*position)
                        .is_some_and(|b| b.declaration.id == **declaration)
                    {
                        return self.shape(
                            states,
                            &arguments.types[*position],
                            arguments.outer,
                            seed,
                            depth + 1,
                        );
                    }
                    frame = arguments.outer;
                }
                let mut frame = seed.substitution;
                while let Some(arguments) = frame {
                    self.budget.step(1)?;
                    if let Some(argument) = arguments.arguments.get(*position)
                        && argument.binder == *declaration
                        && argument.position == *position
                    {
                        let previous = seed.substitution;
                        seed.substitution = arguments.outer;
                        let result = self.shape(states, &argument.argument, env, seed, depth + 1);
                        seed.substitution = previous;
                        return result;
                    }
                    frame = arguments.outer;
                }
                if let Some(binders) = self.open
                    && binders
                        .get(*position)
                        .is_some_and(|binder| &binder.declaration.id == *declaration)
                {
                    for state in &mut states {
                        state.store(
                            seed.root,
                            &seed.path,
                            Content::Open(seed.origin),
                            self.budget,
                        )?;
                    }
                    return Ok(states);
                }
            }

            TypeTerm::Tuple(types) => {
                for (index, ty) in types.iter().enumerate() {
                    self.budget.reserve(1)?;
                    seed.path.push(ResultComponent::TupleElement(index));
                    states = self.shape(states, ty, env, seed, depth + 1)?;
                    seed.path.pop();
                }
                return Ok(states);
            }
            TypeTerm::Nominal { declaration, .. }
                if Some(*declaration) == self.core.owned_bytes =>
            {
                return Ok(states);
            }
            TypeTerm::Nominal { declaration, .. }
                if self.inventory.every_field_is_never(declaration) =>
            {
                return self.no_value(states, seed);
            }
            TypeTerm::Nominal {
                declaration,
                arguments,
            } => {
                use crate::analysis::typed::CollectionStorage;
                for repr in self.core.collections.representations() {
                    self.budget.step(1)?;
                    if repr.declaration.id == **declaration {
                        return match (repr.storage, arguments.as_slice()) {
                            (CollectionStorage::BorrowedList { .. }, [_]) => {
                                seed.borrows = true;
                                Ok(states)
                            }
                            (_, [element]) => {
                                self.opaque_elements(states, element, env, seed, depth)
                            }
                            _ => self.unknown_shape(states, seed),
                        };
                    }
                }
                for repr in &self.core.native.representations {
                    self.budget.step(1)?;
                    if repr.owner.id == **declaration {
                        return match arguments.as_slice() {
                            [payload] => self.opaque_elements(states, payload, env, seed, depth),
                            _ => self.unknown_shape(states, seed),
                        };
                    }
                }
                for scope in &self.core.native.protection {
                    self.budget.step(1)?;
                    if scope.owner.id == **declaration {
                        return self.unknown_shape(states, seed);
                    }
                }
                self.budget.step(1)?;
                if self
                    .core
                    .result
                    .is_some_and(|result| *declaration == result.declaration)
                {
                    for state in &mut states {
                        self.add_source(state, seed.root, seed.origin, &seed.path)?;
                    }
                }
                let mut frame = env;
                while let Some(ancestor) = frame {
                    self.budget.step(1)?;
                    if ancestor.nominal == *declaration {
                        return self.unknown_shape(states, seed);
                    }
                    frame = ancestor.outer;
                }
                let declarations = &self.inventory.type_facts().declarations;
                if let Some(facts) = declarations.get(declaration) {
                    let env = Arguments {
                        nominal: declaration,
                        binders: &facts.binders,
                        types: arguments,
                        outer: env,
                    };
                    match &facts.shape {
                        DeclarationShape::Record { fields } => {
                            return self.seed_fields(states, fields, &env, seed, depth);
                        }
                        DeclarationShape::Enum { variants } => {
                            let mut plain = selected.is_none()
                                && !seed.aliased
                                && variants.len() > 1
                                && self
                                    .core
                                    .result
                                    .is_none_or(|result| *declaration != result.declaration);
                            let borrowed = std::mem::replace(&mut seed.borrows, false);
                            let mut result = Vec::new();
                            for variant in variants {
                                self.budget.step(1)?;
                                let tag = &variant.declaration.id;
                                if selected.is_some_and(|selected| selected != tag) {
                                    continue;
                                }
                                self.budget.reserve(1)?;
                                let constructor = Arc::new(Constructor::Variant(tag));
                                let mut branch = Vec::new();
                                for state in &states {
                                    let mut state = state.fork(self.budget)?;
                                    state.store(
                                        seed.root,
                                        &seed.path,
                                        Content::Test(constructor.clone(), true),
                                        self.budget,
                                    )?;
                                    self.budget.reserve(1)?;
                                    branch.push(state);
                                }
                                match &variant.payload {
                                    Payload::Unit => {}
                                    Payload::Record(fields) => {
                                        branch =
                                            self.seed_fields(branch, fields, &env, seed, depth)?
                                    }
                                    Payload::Tuple(types) => {
                                        for (index, ty) in types.iter().enumerate() {
                                            self.budget.reserve(1)?;
                                            seed.path.push(ResultComponent::VariantPayload {
                                                variant: tag,
                                                index,
                                            });
                                            branch = self.shape(
                                                branch,
                                                ty,
                                                Some(&env),
                                                seed,
                                                depth + 1,
                                            )?;
                                            seed.path.pop();
                                        }
                                    }
                                }
                                self.budget.step(states.len())?;
                                plain = plain
                                    && branch.len() == states.len()
                                    && branch
                                        .iter()
                                        .zip(&states)
                                        .all(|(new, old)| new.facts() == old.facts() + 1);
                                result.extend(branch);
                            }
                            plain &= !seed.borrows;
                            seed.borrows |= borrowed;
                            return Ok(if plain { states } else { result });
                        }
                        DeclarationShape::Function { .. } => {}
                    }
                }
            }
            _ => {}
        }
        self.unknown_shape(states, seed)
    }

    fn no_value(
        &mut self,
        mut states: Alternatives<'g>,
        seed: &Seed<'_, 'g>,
    ) -> Work<Alternatives<'g>> {
        for state in &mut states {
            state.store(seed.root, &seed.path, Content::NoValue, self.budget)?;
        }
        Ok(states)
    }

    fn unknown_shape(
        &mut self,
        mut states: Alternatives<'g>,
        seed: &Seed<'_, 'g>,
    ) -> Work<Alternatives<'g>> {
        for state in &mut states {
            state.store(
                seed.root,
                &seed.path,
                Content::Unclassified(seed.origin),
                self.budget,
            )?;
        }
        Ok(states)
    }

    fn seed_fields(
        &mut self,
        mut states: Alternatives<'g>,
        fields: &[MemberType<'g>],
        env: &Arguments<'_, 'g>,
        seed: &mut Seed<'_, 'g>,
        depth: usize,
    ) -> Work<Alternatives<'g>> {
        for field in fields {
            if matches!(field.ty.as_ref(), TypeTerm::Primitive(p) if p.name() == "never") {
                continue;
            }
            self.budget.reserve(1)?;
            seed.path
                .push(ResultComponent::Field(&field.declaration.id));
            states = self.shape(states, &field.ty, Some(env), seed, depth + 1)?;
            seed.path.pop();
        }
        Ok(states)
    }
}
