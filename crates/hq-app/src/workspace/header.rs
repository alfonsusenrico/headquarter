//! The session header above the terminal pane
//! (`openspec/changes/add-session-header/design.md`, D1 to D4): title, folder and
//! branch, then the model, the context meter, what is left and the cost, each only
//! when the session's agent reports it.

use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, HighlightStyle, InteractiveElement,
    IntoElement, MouseButton, ParentElement, StatefulInteractiveElement, Styled, StyledText,
    Window, div, px,
};
use gpui_component::Sizable;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::tooltip::Tooltip;
use hq_protocol::SessionInfo;
use hq_signals::details::SessionDetails;

use super::Workspace;
use crate::header::{self, HeaderLine};
use crate::terminal::view::hsla;

/// One line with room (refresh-pane-and-status D3).
pub(super) const HEADER_HEIGHT: f32 = 38.0;
/// Space reserved at the header's right end for the Shell (`>_`) and Shortcuts (`?`) controls.
const HEADER_ACTIONS_PX: f32 = 76.0;
/// How long "Copied" shows after the folder is copied.
const COPIED_FOR: Duration = Duration::from_secs(1);
const LEFT_NOTE: &str = "Context left in the model's window. Automatic compaction runs near the end of it unless its threshold was changed.";

impl Workspace {
    /// Tells the host which session the pane shows, when that changed.
    pub(super) fn follow_shown(&mut self) {
        let shown = self.shown_id().map(str::to_owned);
        if self.followed.as_ref() == Some(&shown) {
            return;
        }
        // The shown session's host follows it; every other host follows nothing
        // (add-merged-host-list D2).
        let host = shown.as_deref().map(|id| self.host_of(id));
        let mut told = false;
        for (owner, control) in &self.hosts.controls {
            let follow = shown.as_deref().filter(|_| host.as_ref() == Some(owner));
            told |= control.follow(follow) && follow.is_some() == shown.is_some();
        }
        if told || shown.is_none() {
            self.details_open = false;
            self.followed = Some(shown);
        }
    }

    /// The pane: the session's header over its terminal or its details, or the What's
    /// new page over both.
    pub(super) fn render_pane(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.whats_new_shown() {
            return self.render_whats_new(cx);
        }
        if let Some(office) = &self.office {
            return office.element();
        }
        let body = self.render_pane_body(cx);
        let Some(session) = self.shown_id().and_then(|id| self.session(id)).cloned() else {
            return body;
        };
        // The window's buttons sit over the header's right end on Windows.
        let pane_width = f32::from(window.viewport_size().width)
            - self.sidebar_width()
            - super::caption::caption_reserved();
        let header = self.render_session_header(&session, pane_width, cx);
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex_1().min_h(px(0.)).child(body))
            .children(
                self.details_open
                    .then(|| self.render_details_popover(&session, cx)),
            )
            .into_any_element()
    }

    fn render_session_header(
        &self,
        session: &SessionInfo,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chrome = self.theme.chrome;
        let background = super::translucent(self.theme.palette.background, self.appearance.opacity);
        let details = self.details.get(&session.id).cloned().unwrap_or_default();
        let title = hq_protocol::sidebar::display_title(session);
        let full_folder =
            hq_protocol::sidebar::home_path(&session.cwd, self.home_of(&self.host_of(&session.id)));
        let beside = match hq_protocol::sidebar::beside(session) {
            Some(hq_protocol::sidebar::Beside::Review) => Some(("review", chrome.violet)),
            Some(hq_protocol::sidebar::Beside::Background) => Some(("background", chrome.teal)),
            None => None,
        }
        .zip(hq_protocol::sidebar::beside_detail(session))
        // Beside a turn still going (show-background-while-working D2).
        .or_else(|| {
            hq_protocol::sidebar::behind_working(session)
                .map(|counts| (("background", chrome.teal), counts))
        })
        .map(|((word, color), detail)| (word, color, detail));
        // The counts keep their room, a background agent's title takes what is left.
        let reserved = beside.as_ref().map(|(word, ..)| {
            match hq_protocol::sidebar::background_counts(&session.background) {
                Some(counts) if *word == "background" => format!("{word} {counts}"),
                _ => (*word).to_owned(),
            }
        });
        let line = HeaderLine::new(&title, &full_folder, &details)
            .with_beside(reserved)
            .fitted((width - HEADER_ACTIONS_PX).max(0.0));
        let separator = || div().flex_none().text_color(hsla(chrome.track)).child("·");
        let muted = |text: String| div().flex_none().text_color(hsla(chrome.muted)).child(text);
        let copied = self.copied_at.is_some_and(|at| at.elapsed() < COPIED_FOR);
        let copy_path = session.cwd.clone();

        let mut left = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(self.marks.element(session.agent, 18., chrome.muted))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(hsla(chrome.text))
                    .child(line.title.clone()),
            )
            .child(div().flex_none().text_color(hsla(chrome.track)).child("│"))
            .child(
                div()
                    .id("header-folder")
                    .when(cfg!(windows), |control| control.occlude())
                    .flex_none()
                    .cursor_pointer()
                    .text_color(hsla(chrome.muted))
                    .hover(|style| style.underline())
                    .child(if copied {
                        "Copied".to_owned()
                    } else {
                        line.folder.clone()
                    })
                    .tooltip(move |window, cx| {
                        Tooltip::new(format!("{full_folder} (click to copy)")).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_path.clone()));
                        this.copied_at = Some(Instant::now());
                        cx.notify();
                        // Redraw once more when "Copied" should go.
                        cx.spawn_in(window, async move |this, cx| {
                            cx.background_executor().timer(COPIED_FOR).await;
                            let _ = this.update(cx, |_, cx| cx.notify());
                        })
                        .detach();
                    })),
            );
        if let Some(branch) = &line.branch {
            left = left.child(separator()).child(muted(format!("⎇ {branch}")));
        }
        // What runs in the background or waits for review (add-background-work-status D5).
        if let Some((word, color, detail)) = beside {
            let words = StyledText::new(format!("{word} {detail}")).with_highlights([(
                0..word.len(),
                HighlightStyle {
                    color: Some(hsla(color)),
                    font_weight: Some(gpui::FontWeight::SEMIBOLD),
                    ..HighlightStyle::default()
                },
            )]);
            // Only the room left over, so the title keeps its width first.
            left = left.child(separator()).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(chrome.muted))
                    .child(words),
            );
        }

        let mut right = div().flex_none().flex().items_center().gap(px(10.));
        let mut first = true;
        let mut push = |right: gpui::Div, element: AnyElement| {
            let right = if first {
                right
            } else {
                right.child(separator())
            };
            first = false;
            right.child(element)
        };
        if let Some(model) = &line.model {
            right = push(right, muted(model.clone()).into_any_element());
        }
        if let Some(used) = line.used {
            right = push(right, self.render_meter(used, cx));
        }
        if let Some(left_words) = &line.left {
            right = push(
                right,
                div()
                    .id("header-left")
                    .when(cfg!(windows), |control| control.occlude())
                    .flex_none()
                    .text_color(hsla(chrome.muted))
                    .child(left_words.clone())
                    .tooltip(|window, cx| Tooltip::new(LEFT_NOTE).build(window, cx))
                    .into_any_element(),
            );
        }
        if let Some(cost) = &line.cost {
            right = push(right, muted(cost.clone()).into_any_element());
        }
        right = right.child(self.render_header_actions(session, !first, cx));

        div()
            .when(cfg!(windows), |header| {
                header.window_control_area(gpui::WindowControlArea::Drag)
            })
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(16.))
            .pl(px(16.))
            .pr(px(16. + super::caption::caption_reserved()))
            .text_size(px(12.5))
            .bg(background)
            .border_b_1()
            .border_color(hsla(chrome.sidebar_line))
            .child(left)
            .child(right)
            .into_any_element()
    }

    /// Subtle `>_` shell toggle (for live hosted sessions) and `?` shortcuts button at the
    /// right end of the session header across all desktop platforms (D2.2), occluded from
    /// window drag on Windows.
    fn render_header_actions(
        &self,
        session: &SessionInfo,
        has_details: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chrome = self.theme.chrome;
        let can_shell = matches!(self.pane, super::Pane::Terminal { .. })
            && session.live
            && session.external.is_none();
        let shell_open = self.shell_panels.contains(&session.id);
        let mut hover = hsla(chrome.selected);
        hover.a = 0.65;
        let mut active_bg = hsla(chrome.accent);
        active_bg.a = 0.16;
        let mut group = div().flex_none().flex().items_center().gap(px(4.));
        if has_details {
            group = group.child(
                div()
                    .flex_none()
                    .mr(px(4.))
                    .text_color(hsla(chrome.track))
                    .child("│"),
            );
        }
        if can_shell {
            let tip = shell_button_tooltip(crate::shortcuts::MAC);
            group = group.child(
                div()
                    .id("header-shell")
                    .when(cfg!(windows), |control| control.occlude())
                    .flex_none()
                    .h(px(24.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_size(px(11.5))
                    .text_color(hsla(if shell_open {
                        chrome.accent
                    } else {
                        chrome.muted
                    }))
                    .when(shell_open, |button| button.bg(active_bg))
                    .hover(move |style| style.bg(hover).text_color(hsla(chrome.text)))
                    .child(">_")
                    .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_shell(window, cx);
                    })),
            );
        }
        let help_tip = shortcuts_button_tooltip(crate::shortcuts::MAC);
        group = group.child(
            div()
                .id("header-shortcuts")
                .when(cfg!(windows), |control| control.occlude())
                .flex_none()
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_size(px(12.))
                .text_color(hsla(chrome.muted))
                .hover(move |style| style.bg(hover).text_color(hsla(chrome.text)))
                .child("?")
                .tooltip(move |window, cx| Tooltip::new(help_tip).build(window, cx))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_shortcuts(window, cx);
                })),
        );
        group.into_any_element()
    }

    /// A 40 px bar and "62% context"; amber from 80% used. Clicking opens the details.
    fn render_meter(&self, used: f64, cx: &mut Context<Self>) -> AnyElement {
        let chrome = self.theme.chrome;
        let color = if used >= 80.0 {
            chrome.amber
        } else {
            chrome.text
        };
        let filled = meter_fill(used);
        div()
            .id("header-meter")
            .when(cfg!(windows), |control| control.occlude())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(4.))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|style| style.bg(gpui::transparent_white()))
            .child(
                div()
                    .w(px(METER_WIDTH))
                    .h(px(5.))
                    .rounded(px(3.))
                    .bg(hsla(chrome.track))
                    .child(div().w(px(filled)).h_full().rounded(px(3.)).bg(hsla(color))),
            )
            .child(
                div()
                    .text_color(hsla(chrome.muted))
                    .child(header::context_words(used)),
            )
            .tooltip(|window, cx| Tooltip::new("Token details").build(window, cx))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.details_open = !this.details_open;
                cx.notify();
            }))
            .into_any_element()
    }

    /// The token details under the header's right end (D4).
    fn render_details_popover(&self, session: &SessionInfo, cx: &mut Context<Self>) -> AnyElement {
        let chrome = self.theme.chrome;
        let details: SessionDetails = self.details.get(&session.id).cloned().unwrap_or_default();
        let row = |label: &str, value: String| {
            div()
                .flex()
                .justify_between()
                .gap(px(16.))
                .child(div().text_color(hsla(chrome.muted)).child(label.to_owned()))
                .child(div().text_color(hsla(chrome.text)).child(value))
        };
        let mut panel = div()
            .id("details-popover")
            .absolute()
            .top(px(HEADER_HEIGHT + 4.))
            .right(px(10.))
            .w(px(280.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .rounded(px(10.))
            .border_1()
            .border_color(hsla(chrome.sidebar_line))
            .bg(hsla(chrome.sidebar))
            .shadow_lg()
            .text_size(px(12.5))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.details_open = false;
                cx.notify();
            }));
        if let Some(tokens) = &details.tokens {
            for (label, value) in [
                ("Input tokens", tokens.input),
                ("Output tokens", tokens.output),
                ("Cache read", tokens.cache_read),
                ("Cache write", tokens.cache_write),
            ] {
                if let Some(value) = value {
                    panel = panel.child(row(label, header::tokens(value)));
                }
            }
        }
        if let Some(window_size) = details.context_window {
            panel = panel.child(row("Context window", header::tokens(window_size)));
        }
        let started = i64::try_from(session.created_at)
            .ok()
            .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
            .map(|at| {
                at.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%b %-d, %-I:%M %p")
                    .to_string()
            });
        if let Some(started) = started {
            panel = panel.child(row("Started", started));
        }
        if let Some(conversation) = session.agent_session_id.clone() {
            let shown = header::middle(&conversation, 18);
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(div().text_color(hsla(chrome.muted)).child("Session id"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().text_color(hsla(chrome.text)).child(shown))
                            .child(
                                Button::new("copy-session-id")
                                    .ghost()
                                    .xsmall()
                                    .label("Copy")
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            conversation.clone(),
                                        ));
                                    }),
                            ),
                    ),
            );
        }
        panel
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .into_any_element()
    }
}

/// The context meter's track width. The fill is measured against the same width, so 96% fills
/// 96% of the track.
const METER_WIDTH: f32 = 60.0;

/// How much of the meter's track `used` percent fills, in pixels.
fn meter_fill(used: f64) -> f32 {
    (used / 100.0).clamp(0.0, 1.0) as f32 * METER_WIDTH
}

fn shell_button_tooltip(mac: bool) -> &'static str {
    if mac {
        "Shell panel (⌘T)"
    } else {
        "Shell panel (Ctrl-Shift-T)"
    }
}

fn shortcuts_button_tooltip(mac: bool) -> &'static str {
    if mac {
        "Keyboard shortcuts (⌘/)"
    } else {
        "Keyboard shortcuts (Ctrl-Shift-/)"
    }
}

#[cfg(test)]
mod meter_tests {
    use super::*;

    #[test]
    fn the_fill_matches_the_percentage_of_the_track() {
        assert!((meter_fill(96.0) - 57.6).abs() < 0.01);
        assert_eq!(meter_fill(0.0), 0.0);
        assert_eq!(meter_fill(140.0), METER_WIDTH);
    }

    #[test]
    fn header_action_tooltips_match_platform_shortcuts() {
        assert_eq!(shell_button_tooltip(true), "Shell panel (⌘T)");
        assert_eq!(shell_button_tooltip(false), "Shell panel (Ctrl-Shift-T)");
        assert_eq!(shortcuts_button_tooltip(true), "Keyboard shortcuts (⌘/)");
        assert_eq!(
            shortcuts_button_tooltip(false),
            "Keyboard shortcuts (Ctrl-Shift-/)"
        );
    }
}
