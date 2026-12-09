/// The ownership route a standard-library implementation takes, named by the typed fact that admits it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImplementationRoute {
    Collection,
    Equality,
    Output,
    Scalar,
}

impl ImplementationRoute {
    fn rank(self) -> u8 {
        match self {
            Self::Collection => 2,
            Self::Output => 1,
            Self::Equality | Self::Scalar => 0,
        }
    }

    pub(in crate::analysis) fn stamped(existing: Option<Self>, new: Self) -> Self {
        match existing {
            Some(held) if held.rank() >= new.rank() => held,
            _ => new,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ImplementationRoute::{self, *};

    const ALL: [ImplementationRoute; 4] = [Collection, Equality, Output, Scalar];

    fn rank(route: ImplementationRoute) -> u8 {
        match route {
            Collection => 2,
            Output => 1,
            Equality | Scalar => 0,
        }
    }

    fn stamp_in_order(order: &[ImplementationRoute]) -> Option<ImplementationRoute> {
        order.iter().fold(None, |held, &route| {
            Some(ImplementationRoute::stamped(held, route))
        })
    }

    #[test]
    fn the_stronger_route_wins_whichever_stamp_comes_first() {
        for first in ALL {
            for second in ALL {
                let stamped = stamp_in_order(&[first, second]).unwrap();
                assert!(
                    rank(stamped) == rank(first).max(rank(second)),
                    "{first:?} then {second:?} stamped {stamped:?}"
                );
            }
        }
    }

    #[test]
    fn collection_then_output_then_provider_holds_in_every_order() {
        let orders = [
            [Collection, Output, Scalar],
            [Collection, Scalar, Output],
            [Output, Collection, Scalar],
            [Output, Scalar, Collection],
            [Scalar, Collection, Output],
            [Scalar, Output, Collection],
        ];
        for order in orders {
            assert_eq!(stamp_in_order(&order), Some(Collection), "{order:?}");
        }
        for order in [
            [Output, Equality],
            [Equality, Output],
            [Output, Scalar],
            [Scalar, Output],
        ] {
            assert_eq!(stamp_in_order(&order), Some(Output), "{order:?}");
        }
    }

    #[test]
    fn a_provider_route_is_kept_when_a_provider_route_meets_it() {
        assert_eq!(stamp_in_order(&[Scalar, Equality]), Some(Scalar));
        assert_eq!(stamp_in_order(&[Equality, Scalar]), Some(Equality));
    }
}
