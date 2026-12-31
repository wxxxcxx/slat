mod display_change_and_pause;
mod entry_and_press;
mod exit_and_restore;
mod lifecycle;
mod memory_guards;
mod monocle;
mod parking_new_windows;
mod tween_exemptions;

fn maximize_rect(
    config: &slat_platform_api::legacy::LayoutConfig,
    display: slat_platform_api::legacy::Rect,
) -> slat_platform_api::legacy::Rect {
    slat_platform_api::legacy::maximize_target_rect(
        display,
        config.space_padding,
        config.container_padding,
    )
}

fn border_rect(
    config: &slat_platform_api::legacy::LayoutConfig,
    display: slat_platform_api::legacy::Rect,
) -> slat_platform_api::legacy::Rect {
    slat_platform_api::legacy::maximized_border_rect(
        display,
        config.space_padding,
        config.container_padding,
        slat_platform_api::legacy::BACKDROP_MAXIMIZED_BORDER_WIDTH,
    )
}
