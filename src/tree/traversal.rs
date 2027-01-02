/*
 * tree/traversal.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use super::{Element, SyntaxTree};
#[cfg(not(target_arch = "wasm32"))]
use std::cell::Cell;

#[cfg(not(target_arch = "wasm32"))]
const DEEP_TREE_STACK_BYTES: usize = 64 * 1024 * 1024;
const BOUNDED_TREE_DEPTH_THRESHOLD: usize = 64;

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static ON_BOUNDED_TREE_STACK: Cell<bool> = const { Cell::new(false) };
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn on_bounded_tree_stack() -> bool {
    ON_BOUNDED_TREE_STACK.with(Cell::get)
}

#[cfg(target_arch = "wasm32")]
pub(crate) const fn on_bounded_tree_stack() -> bool {
    false
}

pub(crate) fn element_requires_bounded_tree_stack(element: &Element<'_>) -> bool {
    if on_bounded_tree_stack() {
        return false;
    }
    let mut stack = vec![(element, 1usize)];
    tree_stack_depth_reaches_threshold(&mut stack)
}

pub(crate) fn elements_require_bounded_tree_stack(elements: &[Element<'_>]) -> bool {
    if on_bounded_tree_stack() {
        return false;
    }
    let mut stack = Vec::with_capacity(BOUNDED_TREE_DEPTH_THRESHOLD);
    stack.extend(elements.iter().map(|element| (element, 1usize)));
    tree_stack_depth_reaches_threshold(&mut stack)
}

pub(crate) fn tree_requires_bounded_tree_stack(tree: &SyntaxTree<'_>) -> bool {
    if on_bounded_tree_stack() {
        return false;
    }
    let mut stack = Vec::with_capacity(BOUNDED_TREE_DEPTH_THRESHOLD);
    stack.extend(tree.elements.iter().map(|element| (element, 1usize)));
    stack.extend(
        tree.table_of_contents
            .iter()
            .map(|element| (element, 1usize)),
    );
    for footnote in &tree.footnotes {
        stack.extend(footnote.iter().map(|element| (element, 1usize)));
    }
    for bibliography in tree.bibliographies.slice() {
        for (_, elements) in bibliography.slice() {
            stack.extend(elements.iter().map(|element| (element, 1usize)));
        }
    }
    tree_stack_depth_reaches_threshold(&mut stack)
}

fn push_tree_elements<'a>(
    stack: &mut Vec<(&'a Element<'a>, usize)>,
    elements: &'a [Element<'a>],
    depth: usize,
) {
    stack.extend(elements.iter().map(|element| (element, depth)));
}

fn tree_stack_depth_reaches_threshold<'a>(
    stack: &mut Vec<(&'a Element<'a>, usize)>,
) -> bool {
    while let Some((element, depth)) = stack.pop() {
        if depth >= BOUNDED_TREE_DEPTH_THRESHOLD {
            return true;
        }
        let child_depth = depth + 1;

        element.visit_child_slices(|children| {
            push_tree_elements(stack, children, child_depth);
        });
    }
    false
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn run_on_bounded_tree_stack<T, F>(name: &str, operation: F) -> T
where
    T: Send,
    F: FnOnce() -> T + Send,
{
    if on_bounded_tree_stack() {
        return operation();
    }
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name(name.to_owned())
            .stack_size(DEEP_TREE_STACK_BYTES)
            .spawn_scoped(
                scope,
                crate::work::worker(|| {
                    ON_BOUNDED_TREE_STACK.with(|marker| {
                        debug_assert!(!marker.get());
                        marker.set(true);
                        let output = operation();
                        marker.set(false);
                        output
                    })
                }),
            )
            .expect("unable to start bounded FTML tree worker");
        match handle.join() {
            Ok(output) => output.finish(),
            Err(payload) => std::panic::resume_unwind(payload),
        }
    })
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn run_on_bounded_tree_stack<T, F>(_name: &str, operation: F) -> T
where
    F: FnOnce() -> T,
{
    operation()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod targeted_tests {
    use super::*;

    #[test]
    fn bounded_stack_checks_short_circuit_inside_worker_and_reenter() {
        assert!(!on_bounded_tree_stack());
        let result = run_on_bounded_tree_stack("traversal-test", || {
            assert!(on_bounded_tree_stack());
            let element = Element::Text(cow!("x"));
            assert!(!element_requires_bounded_tree_stack(&element));
            assert!(!elements_require_bounded_tree_stack(std::slice::from_ref(
                &element
            )));
            let tree = SyntaxTree::default();
            assert!(!tree_requires_bounded_tree_stack(&tree));
            run_on_bounded_tree_stack("traversal-nested", || 7)
        });
        assert_eq!(result, 7);
    }

    #[test]
    fn bounded_stack_worker_panic_is_resumed_on_the_caller() {
        let result = std::panic::catch_unwind(|| {
            let _: () =
                run_on_bounded_tree_stack("traversal-panic", || panic!("worker failure"));
        });
        assert!(result.is_err());
    }

    #[test]
    fn host_fragment_children_use_bounded_tree_stack_and_invocation_walks() {
        let mut element = Element::Text(cow!("leaf"));
        for _ in 0..BOUNDED_TREE_DEPTH_THRESHOLD {
            element = crate::tree::HostFragment::block("nested", "[[nested]]")
                .with_children(vec![element])
                .into_element();
        }

        assert!(element_requires_bounded_tree_stack(&element));
        let tree = SyntaxTree {
            elements: vec![element],
            ..SyntaxTree::default()
        };
        assert!(tree_requires_bounded_tree_stack(&tree));
        assert_eq!(
            tree.module_invocations(crate::layout::Layout::Wikijump)
                .len(),
            BOUNDED_TREE_DEPTH_THRESHOLD,
        );
    }
}
