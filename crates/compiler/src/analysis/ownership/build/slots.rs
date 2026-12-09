use super::*;
use std::ops::{Deref, Index, IndexMut};

#[derive(Default)]
pub(in crate::analysis::ownership) struct Slots<'g> {
    locals: Vec<Local<'g>>,
    types: Vec<(NodeId, Type<'g>)>,
}

impl<'g> Slots<'g> {
    pub(super) fn push(&mut self, local: Local<'g>, ty: Type<'g>) -> Slot {
        let slot = self.locals.len();
        self.types.push((local.node, ty));
        self.locals.push(local);
        slot
    }

    pub(super) fn ty(&self, slot: Slot) -> &Type<'g> {
        &self.types[slot].1
    }

    pub(in crate::analysis::ownership) fn into_parts(
        self,
    ) -> (Vec<Local<'g>>, Vec<(NodeId, Type<'g>)>) {
        (self.locals, self.types)
    }
}

impl<'g> Deref for Slots<'g> {
    type Target = [Local<'g>];

    fn deref(&self) -> &[Local<'g>] {
        &self.locals
    }
}

impl<'g> Index<Slot> for Slots<'g> {
    type Output = Local<'g>;

    fn index(&self, slot: Slot) -> &Local<'g> {
        &self.locals[slot]
    }
}

impl IndexMut<Slot> for Slots<'_> {
    fn index_mut(&mut self, slot: Slot) -> &mut Self::Output {
        &mut self.locals[slot]
    }
}
