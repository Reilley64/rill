use super::*;

pub(super) fn equal_i32_literal<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let local = |slot: Slot| slots[slot].place(module);
    let empty = Held::default();
    let Action::EqualI32Literal {
        from,
        literal,
        into,
    } = action
    else {
        unreachable!("dispatched on this action")
    };
    budget.step(1)?;
    require_initialized(slots, state, from, node, budget)?;
    if !matches!(state[into], State::Vacant) {
        return Err(Stop::Pending(node));
    }
    state[from] = State::Vacant;
    state[into] = State::Initialized(empty.clone());
    Ok(Operation::EqualI32Literal {
        from: local(from),
        literal,
        into: local(into),
    })
}

pub(super) fn checked_i32_arithmetic<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        live,
        ..
    } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let local = |slot: Slot| slots[slot].place(module);
    let empty = Held::default();
    let (Action::CheckedI32Multiply { left, into, .. }
    | Action::CheckedI32Add { left, into, .. }
    | Action::CheckedI32Sub { left, into, .. }
    | Action::CheckedI32Div { left, into, .. }
    | Action::CheckedI32Rem { left, into, .. }
    | Action::CheckedI32Mul { left, into, .. }) = action
    else {
        unreachable!("dispatched on this action")
    };
    let right = match action {
        Action::CheckedI32Add { right, .. }
        | Action::CheckedI32Sub { right, .. }
        | Action::CheckedI32Div { right, .. }
        | Action::CheckedI32Rem { right, .. }
        | Action::CheckedI32Mul { right, .. } => Some(right),
        _ => None,
    };
    for operand in std::iter::once(left).chain(right) {
        require_initialized(slots, state, operand, node, budget)?;
        conflict(
            slots,
            state,
            &live[pc],
            operand,
            (node, Conflict::Access),
            Access::Observe,
            budget,
        )?;
    }
    budget.step(1)?;
    if !matches!(state[into], State::Vacant) {
        return Err(Stop::Pending(node));
    }
    state[into] = State::Initialized(empty.clone());
    Ok(match action {
        Action::CheckedI32Multiply { literal, .. } => Operation::CheckedI32Multiply {
            left: local(left),
            literal,
            into: local(into),
        },
        Action::CheckedI32Add { right, .. } => Operation::CheckedI32Add {
            left: local(left),
            right: local(right),
            into: local(into),
        },
        Action::CheckedI32Sub { right, .. } => Operation::CheckedI32Sub {
            left: local(left),
            right: local(right),
            into: local(into),
        },
        Action::CheckedI32Div { right, .. } => Operation::CheckedI32Div {
            left: local(left),
            right: local(right),
            into: local(into),
        },
        Action::CheckedI32Rem { right, .. } => Operation::CheckedI32Rem {
            left: local(left),
            right: local(right),
            into: local(into),
        },
        Action::CheckedI32Mul { right, .. } => Operation::CheckedI32Mul {
            left: local(left),
            right: local(right),
            into: local(into),
        },
        _ => unreachable!(),
    })
}

pub(super) fn negate_i32<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame {
        module,
        slots,
        live,
        ..
    } = *frame;
    let Step {
        pc, node, action, ..
    } = step;
    let local = |slot: Slot| slots[slot].place(module);
    let empty = Held::default();
    let Action::NegateI32 { operand, into } = action else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, operand, node, budget)?;
    conflict(
        slots,
        state,
        &live[pc],
        operand,
        (node, Conflict::Access),
        Access::Observe,
        budget,
    )?;
    budget.step(1)?;
    if !matches!(state[into], State::Vacant) {
        return Err(Stop::Pending(node));
    }
    state[into] = State::Initialized(empty.clone());
    Ok(Operation::NegateI32 {
        operand: local(operand),
        into: local(into),
    })
}

pub(super) fn equal_i32<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let local = |slot: Slot| slots[slot].place(module);
    let empty = Held::default();
    let (Action::EqualI32 { left, right, into }
    | Action::NotEqualI32 { left, right, into }
    | Action::LessI32 { left, right, into }
    | Action::LessEqI32 { left, right, into }
    | Action::GreaterI32 { left, right, into }
    | Action::GreaterEqI32 { left, right, into }) = action
    else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, left, node, budget)?;
    require_initialized(slots, state, right, node, budget)?;
    let writable = match state[into] {
        State::Vacant => true,
        State::Initialized(ref held) => held == &empty,
        State::Moved(_) => false,
    };
    if !writable {
        return Err(Stop::Pending(node));
    }
    state[left] = State::Vacant;
    state[right] = State::Vacant;
    state[into] = State::Initialized(empty.clone());
    Ok(match action {
        Action::NotEqualI32 { .. } => Operation::NotEqualI32 {
            left: local(left),
            right: local(right),
            into: local(into),
        },
        Action::LessI32 { .. } => Operation::LessI32 {
            left: local(left),
            right: local(right),
            into: local(into),
        },
        Action::LessEqI32 { .. } => Operation::LessEqI32 {
            left: local(left),
            right: local(right),
            into: local(into),
        },
        Action::GreaterI32 { .. } => Operation::GreaterI32 {
            left: local(left),
            right: local(right),
            into: local(into),
        },
        Action::GreaterEqI32 { .. } => Operation::GreaterEqI32 {
            left: local(left),
            right: local(right),
            into: local(into),
        },
        _ => Operation::EqualI32 {
            left: local(left),
            right: local(right),
            into: local(into),
        },
    })
}

pub(super) fn not_bool<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let local = |slot: Slot| slots[slot].place(module);
    let empty = Held::default();
    let Action::NotBool { operand, into } = action else {
        unreachable!("dispatched on this action")
    };
    require_initialized(slots, state, operand, node, budget)?;
    let writable = match state[into] {
        State::Vacant => true,
        State::Initialized(ref held) => held == &empty,
        State::Moved(_) => false,
    };
    if !writable {
        return Err(Stop::Pending(node));
    }
    state[operand] = State::Vacant;
    state[into] = State::Initialized(empty.clone());
    Ok(Operation::NotBool {
        operand: local(operand),
        into: local(into),
    })
}

pub(super) fn format_i32_template<'a, 'g>(
    frame: &Frame<'_, 'a, 'g>,
    step: Step<'g>,
    state: &mut [State],
    budget: &mut Budget,
) -> ResultOf<Operation<'g>> {
    let Frame { module, slots, .. } = *frame;
    let Step { node, action, .. } = step;
    let local = |slot: Slot| slots[slot].place(module);
    let empty = Held::default();
    let Action::FormatI32Template { first, count, into } = action else {
        unreachable!("dispatched on this action")
    };
    budget.step(count)?;
    budget.reserve(count)?;
    let mut holes = Vec::with_capacity(count);
    for scratch in first..first + count {
        require_initialized(slots, state, scratch, node, budget)?;
        holes.push(local(scratch));
    }
    if !matches!(state[into], State::Vacant) {
        return Err(Stop::Pending(node));
    }
    for scratch in &mut state[first..first + count] {
        *scratch = State::Vacant;
    }
    state[into] = State::Initialized(empty.clone());
    Ok(Operation::FormatI32Template {
        holes,
        into: local(into),
    })
}
