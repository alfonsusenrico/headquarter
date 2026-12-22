//! The office over the pane (`openspec/changes/add-office-view/design.md`, D2). The shown
//! session stays attached behind it. Without the keyboard its terminal takes no keys, and
//! its replies stay unread.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, Sizable};

use super::{Pane, Workspace};
use crate::office::{Cast, OfficeEvent, OfficeView};
use crate::settings;
use crate::terminal::view::hsla;

const ICON: &str = "icons/building-2.svg";

pub(super) struct Office {
    view: Entity<OfficeView>,
    _events: Subscription,
    /// Follows the workspace's sessions, groups and theme.
    _follow: Subscription,
}

impl Office {
    pub(super) fn element(&self) -> AnyElement {
        self.view.clone().into_any_element()
    }
}

impl Workspace {
    fn cast(&self) -> Cast {
        Cast::of(&self.sessions, &self.groups, &self.row_hosts())
    }

    pub(super) fn toggle_office(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.office.is_some() && !self.whats_new_shown() {
            self.close_office(window, cx);
            return;
        }
        self.leave_whats_new();
        if self.office.is_none() {
            self.office = Some(self.new_office(window, cx));
        }
        if let Some(office) = &self.office {
            window.focus(&office.view.focus_handle(cx), cx);
        }
        self.details_open = false;
        cx.notify();
    }

    fn new_office(&self, window: &mut Window, cx: &mut Context<Self>) -> Office {
        let (cast, theme) = (self.cast(), self.theme.clone());
        let shown = self.shown_id().map(str::to_owned);
        let visible = self.window_visible;
        let view = cx.new(|cx| {
            let still = settings::reduce_motion();
            OfficeView::new(cast, &theme, still, visible, shown.as_deref(), cx)
        });
        let events = cx.subscribe_in(&view, window, |this, _, event: &OfficeEvent, window, cx| {
            match event {
                OfficeEvent::Open(id) => this.open(id, window, cx),
                // Escape closes what lies over the office first.
                OfficeEvent::Leave if this.usage_open.is_some() => {
                    this.usage_open = None;
                    cx.notify();
                }
                OfficeEvent::Leave => this.close_office(window, cx),
                OfficeEvent::Stepped(step) => this.follow_office_step(*step, cx),
            }
        });
        let follow = cx.observe_self(|this, cx| {
            let Some(view) = this.office.as_ref().map(|office| office.view.clone()) else {
                return;
            };
            let (cast, theme) = (this.cast(), this.theme.clone());
            view.update(cx, |office, cx| {
                office.follow(cast, &theme, settings::reduce_motion(), cx);
            });
        });
        Office {
            view,
            _events: events,
            _follow: follow,
        }
    }

    /// Back to what the pane showed before, with its keyboard.
    fn close_office(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_office(window, cx);
        match &self.pane {
            Pane::Terminal { view, .. } => window.focus(&view.focus_handle(cx), cx),
            Pane::Details(_) => window.focus(&self.pane_focus, cx),
            Pane::Empty => window.focus(&self.sidebar_focus, cx),
        }
        cx.notify();
    }

    /// Closes the office and tells whether it was open; the caller decides what has the
    /// keyboard next.
    pub(super) fn leave_office(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(office) = self.office.take() else {
            return false;
        };
        office.view.update(cx, |view, _| view.release(window));
        true
    }

    /// Whether the office's clock moves the sidebar too: two clocks would draw the window
    /// up to 24 times a second (add-office-view D7).
    pub(super) fn office_keeps_time(&self) -> bool {
        self.office.is_some()
    }

    fn follow_office_step(&self, step: u64, cx: &mut Context<Self>) {
        let Some((rate, _)) = &self.motion else {
            return;
        };
        if step.is_multiple_of(rate.motion_steps()) {
            cx.notify();
        }
    }

    pub(super) fn set_office_visible(&self, visible: bool, cx: &mut Context<Self>) {
        if let Some(office) = &self.office {
            office
                .view
                .update(cx, |view, cx| view.set_visible(visible, cx));
        }
    }

    /// Beside the search field, and under the search in the rail.
    pub(super) fn render_office_button(&self, rail: bool, cx: &mut Context<Self>) -> AnyElement {
        let chrome = self.theme.chrome;
        let open = self.office.is_some();
        let mut hover = hsla(chrome.selected);
        if rail {
            hover.a = 0.55;
        }
        div()
            .id("office-button")
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .map(|button| {
                if rail {
                    button.h(px(36.)).mb(px(4.)).rounded(px(8.))
                } else {
                    button
                        .size(px(34.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(hsla(chrome.sidebar_line))
                }
            })
            .when(open, |button| button.bg(hsla(chrome.selected)))
            .text_color(hsla(if open { chrome.text } else { chrome.muted }))
            .child(Icon::empty().path(ICON).small())
            .tooltip(|window, cx| {
                Tooltip::new(if crate::shortcuts::MAC {
                    "Office (⌘3)"
                } else {
                    "Office (Ctrl+Shift+3)"
                })
                .build(window, cx)
            })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_office(window, cx)))
            .into_any_element()
    }
}
