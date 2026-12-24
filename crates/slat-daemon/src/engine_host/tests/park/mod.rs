//! Theme helpers shared by the modules in this directory.

use super::*;

/// Leaves the active display on a Known Space that owns no window, so every
/// parked window of the engine belongs to a background Known Space.
///
/// The engine switch and the desktop's visible Space move together: restore
/// scopes its candidates to the Spaces the fake display currently shows, so a
/// test that only changed the engine would leave the display reporting the old
/// Space.
pub(crate) fn switch_to_an_empty_background_space(
    host: &mut EngineHost<TestDesktop, TestWriter, TestDiagnostics>,
    world: &Rc<RefCell<TestWorld>>,
) {
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    assert_eq!(host.spaces.current_space(), Some(SpaceId(8)));
    let mut world = world.borrow_mut();
    world.space = SpaceId(8);
    for display in &mut world.displays {
        display.current_space = Some(SpaceId(8));
    }
}
mod display_rescue;
mod graceful_restore;
mod invisible_spaces;
mod orphan_rescue;
mod shutdown;
