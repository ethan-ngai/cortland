use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::{drag_grip, icon, slashed_icon},
        sidebar::sidebar_item,
    },
    labels::{self, preferences as prefs},
    theme::{CortlandTheme, ui_font},
};
use cortland_core::{AppearanceSettings, SidebarItem};
use gpui_kit::{base::spring, *};

const HEIGHT: f32 = 2.125;
const WIDTH: f32 = 19.;

#[derive(IntoElement)]
pub(super) struct SidebarEditor {
    pub owner: WeakEntity<CortlandApp>,
    pub appearance: AppearanceSettings,
    pub theme: CortlandTheme,
}

#[derive(Clone, Copy)]
struct Entry {
    item: SidebarItem,
    visible: bool,
    glyph: CortlandIcon,
    theme: CortlandTheme,
}

impl Entry {
    fn content(self, shown: f32) -> Div {
        let (_, label, _, _) = sidebar_item(self.item);
        let theme = self.theme;
        div()
            .w_full()
            .h(rems(HEIGHT))
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .opacity(0.44 + 0.56 * shown)
                    .child(icon(self.glyph, px(16.), theme.text_secondary))
                    .child(
                        div()
                            .truncate()
                            .font(ui_font())
                            .text_sm()
                            .text_color(theme.text_primary)
                            .child(label),
                    ),
            )
            .child(slashed_icon(
                CortlandIcon::Eye,
                px(15.),
                theme.text_secondary,
                1. - shown,
            ))
            .child(drag_grip(theme))
    }
}

impl Render for Entry {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.content(f32::from(self.visible))
            .w(rems(WIDTH))
            .rounded_md()
            .bg(self.theme.settings_dropdown_bg)
            .shadow(vec![
                BoxShadow::new(
                    Pixels::ZERO,
                    px(4.),
                    self.theme.dock_shadow_color.alpha(0.32),
                )
                .blur_radius(px(12.)),
            ])
    }
}

#[derive(Default, Clone, Copy)]
struct Interaction {
    hovered: Option<SidebarItem>,
    drag: Option<(SidebarItem, SidebarItem)>,
}

fn change(
    owner: &WeakEntity<CortlandApp>,
    cx: &mut App,
    apply: impl FnOnce(&mut AppearanceSettings),
) {
    let _ = owner.update(cx, |app, cx| {
        let mut next = app.app_settings().clone();
        apply(&mut next.appearance);
        app.update_app_settings(next, cx);
    });
}

impl RenderOnce for SidebarEditor {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state =
            window.use_keyed_state("settings-sidebar-editor", cx, |_, _| Interaction::default());
        let snap = *state.read(cx);
        let drag = snap.drag.filter(|_| cx.has_active_drag());
        let mut preview = self.appearance.clone();
        if let Some((source, target)) = drag {
            preview.move_item(source, target);
        }
        let theme = self.theme;
        let motion = super::NAV_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion());
        let mut rail = div().flex_none().w(rems(WIDTH)).flex().flex_col();
        for (group, heading) in SidebarItem::GROUPS.into_iter().zip([
            None,
            Some(labels::LIBRARY),
            Some(labels::PLAYLISTS),
        ]) {
            if let Some(heading) = heading {
                rail = rail.child(
                    div()
                        .px_2()
                        .pt_3()
                        .pb_1()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(heading.text()),
                );
            }
            let order = self.appearance.ordered_items(group);
            let slots = preview.ordered_items(group);
            for (index, item) in order.iter().copied().enumerate() {
                let (id, label, glyph, _) = sidebar_item(item);
                let visible = item.visible(&self.appearance.sidebar_entries);
                let glyph = if item == SidebarItem::FavoriteSongs {
                    CortlandIcon::favorite(self.appearance.favorite_icon, false)
                } else {
                    glyph
                };
                let entry = Entry {
                    item,
                    visible,
                    glyph,
                    theme,
                };
                let source = drag.is_some_and(|(src, _)| src == item);
                let target = slots.iter().position(|x| *x == item).unwrap_or(index);
                let position = spring(("editor-position", id), target as f32, motion, window, cx);
                let shown = spring(
                    ("editor-visible", id),
                    f32::from(visible),
                    motion,
                    window,
                    cx,
                )
                .clamp(0., 1.);
                let hover = spring(
                    ("editor-hover", id),
                    f32::from(snap.hovered == Some(item) && drag.is_none()),
                    motion,
                    window,
                    cx,
                )
                .clamp(0., 1.);
                let opacity = spring(
                    ("editor-source", id),
                    f32::from(!source),
                    motion,
                    window,
                    cx,
                )
                .clamp(0., 1.);
                let hover_state = state.clone();
                let start = state.clone();
                let over = state.clone();
                let click = self.owner.clone();
                let drop_owner = self.owner.clone();
                let keys = self.owner.clone();
                let previous = index.checked_sub(1).map(|i| order[i]);
                let next = order.get(index + 1).copied();
                // Keep hit targets stationary while the contents slide into their preview slots.
                rail = rail.child(
                    div()
                        .id(SharedString::from(format!("edit-{id}")))
                        .relative()
                        .h(rems(HEIGHT))
                        .w_full()
                        .role(Role::Switch)
                        .aria_label(label)
                        .focusable()
                        .tab_stop(true)
                        .rounded_md()
                        .focus_visible(|el| el.bg(theme.row_active))
                        .cursor(CursorStyle::OpenHand)
                        .on_hover(move |entered, _, cx| {
                            hover_state.update(cx, |s, cx| {
                                if *entered {
                                    s.hovered = Some(item);
                                } else if s.hovered == Some(item) {
                                    s.hovered = None;
                                }
                                cx.notify();
                            })
                        })
                        .on_click(move |_, _, cx| {
                            change(&click, cx, |a| {
                                item.set_visible(&mut a.sidebar_entries, !visible)
                            })
                        })
                        .on_key_down(move |event, _, cx| {
                            let target = match event.keystroke.key.as_str() {
                                "up" => previous,
                                "down" => next,
                                _ => return,
                            };
                            cx.stop_propagation();
                            if let Some(target) = target {
                                change(&keys, cx, |a| a.move_item(item, target));
                            }
                        })
                        .on_drag(item, move |_, _, _, cx| {
                            start.update(cx, |s, cx| {
                                s.drag = Some((item, item));
                                cx.notify();
                            });
                            cx.new(|_| entry)
                        })
                        .on_drag_move(move |event: &DragMoveEvent<SidebarItem>, _, cx| {
                            let src = *event.drag(cx);
                            if group.contains(&src)
                                && event.bounds.contains(&event.event.position)
                                && over.read(cx).drag != Some((src, item))
                            {
                                over.update(cx, |s, cx| {
                                    s.drag = Some((src, item));
                                    cx.notify();
                                });
                            }
                        })
                        .on_drop(move |src: &SidebarItem, _, cx| {
                            change(&drop_owner, cx, |a| a.move_item(*src, item))
                        })
                        .child(
                            entry
                                .content(shown)
                                .relative()
                                .top(rems((position - index as f32) * HEIGHT))
                                .rounded_md()
                                .opacity(opacity)
                                .bg(theme.row_hover.opacity(hover)),
                        ),
                );
            }
        }
        div()
            .flex()
            .flex_wrap()
            .gap_4()
            .py_3()
            .child(
                div()
                    .flex_1()
                    .min_w(rems(10.))
                    .pt_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .font(ui_font())
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_primary)
                            .child(prefs::NAV.text()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.text_secondary)
                            .child(prefs::EDIT_SIDEBAR.text()),
                    ),
            )
            .child(rail)
    }
}
