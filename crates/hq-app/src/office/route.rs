//! The shortest way between two tiles, through doors only (add-office-view D5).

use std::collections::VecDeque;

use super::plan::{Plan, Tile};

/// The tiles to walk, without the first; `None` when there is no way. The last tile may be
/// furniture, such as a chair or a sofa.
pub fn route(plan: &Plan, from: Tile, to: Tile) -> Option<Vec<Tile>> {
    let index = |(x, y): Tile| {
        (x >= 0 && y >= 0 && x < plan.width && y < plan.height)
            .then(|| (y * plan.width + x) as usize)
    };
    let mut came_from: Vec<Option<Tile>> = vec![None; (plan.width * plan.height) as usize];
    let start = index(from)?;
    came_from[start] = Some(from);
    let mut next = VecDeque::from([from]);
    while let Some(here) = next.pop_front() {
        if here == to {
            let mut way = Vec::new();
            let mut tile = to;
            while tile != from {
                way.push(tile);
                tile = came_from[index(tile)?]?;
            }
            way.reverse();
            return Some(way);
        }
        for (dx, dy) in [(0, 1), (0, -1), (1, 0), (-1, 0)] {
            let there = (here.0 + dx, here.1 + dy);
            let Some(at) = index(there) else {
                continue;
            };
            let open = !plan.is_solid(there) || there == to;
            if open && came_from[at].is_none() && plan.connects(here, there) {
                came_from[at] = Some(here);
                next.push_back(there);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::plan::tests::{PANES, cast};
    use super::*;

    #[test]
    fn a_way_goes_step_by_step_through_doors() {
        let plan = Plan::new(&cast(16, 3, 3), PANES[0], 0);
        let desk = plan.desks[0].seat.tile;
        let way = route(&plan, plan.home.tile, desk).expect("a way");
        let mut here = plan.home.tile;
        for step in &way {
            assert_eq!((step.0 - here.0).abs() + (step.1 - here.1).abs(), 1);
            assert!(plan.connects(here, *step), "through a wall at {step:?}");
            assert!(!plan.is_solid(*step) || *step == desk, "over {step:?}");
            here = *step;
        }
        assert_eq!(here, desk);
        assert_eq!(route(&plan, desk, desk), Some(Vec::new()));
        assert_eq!(route(&plan, desk, (-1, 0)), None);
        assert_eq!(route(&plan, (-1, 0), desk), None);
    }
}
