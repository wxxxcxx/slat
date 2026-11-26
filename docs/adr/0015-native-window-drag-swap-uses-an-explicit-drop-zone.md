# Native window drag swap uses an explicit drop zone

> Status: Superseded by ADR-0020.

该原生拖动观察与 Drop Zone 契约已被 ADR-0020 取代。当前方向是 Spool 自有的 Slot Drag：拖到槽位、内容换位、槽位几何不变，普通原生窗口/内容拖动不参与换位。

Spool must not turn an ordinary window drag into a Spool-owned drag. The application keeps ownership of titlebar movement, content drag, Chrome tab transfer, text selection, and other native mouse behavior. Spool only observes pointer and window-move facts.

A real-window Swap Candidate becomes armed only after the same managed source window reports `AXWindowMoved` and the pointer has moved more than 8pt from mouse-down. A stand-in has no native window movement and arms from pointer movement alone.

The swap target is a fixed-size center region, not the whole destination window. The Drop Zone is 320×200pt, centered in the target's Window Interaction Rect, and clamped independently per axis to that rect. Real and stand-in windows use the same rule. Entering the target's interaction rect shows a non-occluding outer frame and the inner Drop Zone; the target content outside the Drop Zone must remain visible, with no full-window material or blur. Only releasing inside the Drop Zone swaps leaf-window slots. Releasing elsewhere leaves native drag behavior intact and lets reconcile return the source to its tiling slot.

Option is not a swap modifier. The old Option-drag path is removed together with application-unhide compensation: native Option-click behavior belongs to macOS and the target application, not Spool.

## Considered alternatives

- **Keep Option as the swap modifier**: rejected because Option-clicking a background app window activates it and hides the current front app, creating an unrelated destructive side effect.
- **Consume or rewrite mouse events**: rejected because it would interfere with native content drag, Chrome tab transfer, and application mouse handling.
- **Use a percentage of the destination window**: rejected because target sizes vary and produce inconsistent hit areas.
- **Use the whole destination window**: rejected because ordinary window movement would too easily become an accidental swap.
