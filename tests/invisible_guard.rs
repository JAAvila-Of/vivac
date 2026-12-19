//! A write whose text carries an invisible character is refused whole.

mod common;
use common::Sandbox;

#[test]
fn add_with_a_zero_width_space_in_the_title_exits_3_and_writes_nothing() {
    let c = Sandbox::new_seeded("invisible-add");
    let before = c.log();
    let (out, code) = c.run(&["add", "Quiet\u{200B}title", "--why", "a reason"]);
    assert_eq!(code, 3, "{out}");
    assert!(out.contains("invisible character"), "{out}");
    assert!(out.contains("U+200B at character 6"), "{out}");
    assert_eq!(before, c.log(), "{out}");
}
