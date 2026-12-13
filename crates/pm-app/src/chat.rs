//! Chat panel: a conversation with the modelling agent (`pm_ai::ChatSession`). Turns run on a
//! background thread; events stream back over a channel. The agent edits the model through the
//! engine tools, and the engine's `on_change` refreshes the rest of the UI.
use crate::editor::{EditorEvent, EditorOpts, TextEditor};
use crate::theme::Theme;
use crate::widgets::{button, icon_button, primary_button, status_chip};
use futures::StreamExt;
use gpui::{
    Context, Entity, FocusHandle, Focusable, ScrollHandle, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use pm_ai::{AiConfig, ChatEvent, ChatSession};
use pm_engine::SharedEngine;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

enum Item {
    User(String),
    Assistant(String),
    Tool {
        id: String,
        name: String,
        input: String,
        done: Option<(bool, String)>,
    },
    Error(String),
}

pub struct ChatPanel {
    engine: SharedEngine,
    session: Arc<Mutex<ChatSession>>,
    has_key: bool,
    model: String,
    input: Entity<TextEditor>,
    items: Vec<Item>,
    running: bool,
    cancel: Arc<AtomicBool>,
    scroll: ScrollHandle,
    expanded_tool: Option<String>,
    _sub: Subscription,
}

impl Focusable for ChatPanel {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl ChatPanel {
    pub fn new(engine: SharedEngine, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config = AiConfig::load();
        let has_key = config.api_key.as_deref().is_some_and(|k| !k.is_empty());
        let model = config.model.clone();
        let input = cx.new(|cx| {
            TextEditor::new(
                EditorOpts::prompt(),
                "Describe a change, e.g. \"make the holes 6 mm\"",
                cx,
            )
        });
        let sub = cx.subscribe(&input, |this: &mut Self, _, ev: &EditorEvent, cx| {
            if let EditorEvent::Submit = ev {
                this.submit(cx);
            }
        });
        Self {
            engine,
            session: Arc::new(Mutex::new(ChatSession::new(config))),
            has_key,
            model,
            input,
            items: vec![],
            running: false,
            cancel: Arc::new(AtomicBool::new(false)),
            scroll: ScrollHandle::new(),
            expanded_tool: None,
            _sub: sub,
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() || self.running {
            return;
        }
        self.input.update(cx, |i, cx| i.clear(cx));
        self.items.push(Item::User(text.clone()));
        if !self.has_key {
            self.items.push(Item::Error(
                "No API key. Set ANTHROPIC_API_KEY, or add api_key = \"...\" to ~/.config/paramod/settings.toml, then restart.".into(),
            ));
            cx.notify();
            return;
        }
        self.running = true;
        self.cancel.store(false, Ordering::SeqCst);
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<ChatEvent>();
        let session = self.session.clone();
        let engine = self.engine.clone();
        let cancel = self.cancel.clone();
        std::thread::Builder::new()
            .name("pm-chat".into())
            .spawn(move || {
                let mut s = session.lock().unwrap_or_else(|e| e.into_inner());
                let tx2 = tx.clone();
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    s.send(&text, &engine, &cancel, &mut |ev| {
                        let _ = tx2.unbounded_send(ev);
                    })
                }));
                if r.is_err() {
                    let _ = tx.unbounded_send(ChatEvent::Error("chat agent crashed".into()));
                    let _ = tx.unbounded_send(ChatEvent::Done);
                }
            })
            .ok();
        cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                let done = matches!(ev, ChatEvent::Done);
                if this.update(cx, |p, cx| p.on_event(ev, cx)).is_err() || done {
                    break;
                }
            }
            let _ = this.update(cx, |p, cx| {
                p.running = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn on_event(&mut self, ev: ChatEvent, cx: &mut Context<Self>) {
        match ev {
            ChatEvent::Text(t) => {
                if let Some(Item::Assistant(s)) = self.items.last_mut() {
                    s.push_str(&t);
                } else {
                    self.items.push(Item::Assistant(t));
                }
            }
            ChatEvent::ToolStart { id, name, input } => self.items.push(Item::Tool {
                id,
                name,
                input,
                done: None,
            }),
            ChatEvent::ToolEnd { id, ok, summary } => {
                for it in self.items.iter_mut().rev() {
                    if let Item::Tool { id: tid, done, .. } = it
                        && *tid == id
                    {
                        *done = Some((ok, summary));
                        break;
                    }
                }
            }
            ChatEvent::Done => self.running = false,
            ChatEvent::Error(e) => self.items.push(Item::Error(e)),
        }
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Transcript summary for the self-test: `U:..`, `A:..`, `T:name:ok|fail|pending`, `E:..`.
    pub fn probe(&self) -> Vec<String> {
        self.items
            .iter()
            .map(|i| match i {
                Item::User(t) => format!("U:{t}"),
                Item::Assistant(t) => format!("A:{t}"),
                Item::Tool { name, done, .. } => format!(
                    "T:{name}:{}",
                    match done {
                        Some((true, _)) => "ok",
                        Some((false, _)) => "fail",
                        None => "pending",
                    }
                ),
                Item::Error(e) => format!("E:{e}"),
            })
            .collect()
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::SeqCst);
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.items.clear();
        self.session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        cx.notify();
    }
}

impl Render for ChatPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(32.))
            .px(px(10.))
            .border_b_1()
            .border_color(Theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(Theme::text())
                            .child("Assistant"),
                    )
                    .when(!self.model.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(Theme::text_faint())
                                .child(self.model.clone()),
                        )
                    }),
            )
            .child(
                icon_button("chat-clear", "eraser", "Clear conversation")
                    .on_click(cx.listener(|p, _, _, cx| p.clear(cx))),
            );

        let mut list = div()
            .id("chat-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(10.))
            .gap(px(10.));
        if self.items.is_empty() {
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(Theme::text_muted())
                    .child("Ask for a model or a change. The assistant reads the source, edits it, checks diagnostics and renders to verify.")
                    .when(!self.has_key, |d| {
                        d.child(
                            div()
                                .mt(px(6.))
                                .p(px(8.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(Theme::warning())
                                .text_color(Theme::warning())
                                .child("Chat is off: no API key. Set ANTHROPIC_API_KEY or add api_key to ~/.config/paramod/settings.toml."),
                        )
                    }),
            );
        }
        for (i, it) in self.items.iter().enumerate() {
            let el = match it {
                Item::User(t) => div()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .max_w(relative_w())
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(Theme::raised())
                            .text_size(px(12.5))
                            .text_color(Theme::text())
                            .child(t.clone()),
                    )
                    .into_any_element(),
                Item::Assistant(t) => div()
                    .text_size(px(12.5))
                    .text_color(Theme::text())
                    .child(t.clone())
                    .into_any_element(),
                Item::Error(t) => div()
                    .text_size(px(12.))
                    .text_color(Theme::error())
                    .child(t.clone())
                    .into_any_element(),
                Item::Tool {
                    id,
                    name,
                    input,
                    done,
                } => {
                    let (color, mark) = match done {
                        None => (Theme::info(), "ellipsis"),
                        Some((true, _)) => (Theme::ok(), "check"),
                        Some((false, _)) => (Theme::error(), "x"),
                    };
                    let open = self.expanded_tool.as_deref() == Some(id.as_str());
                    let idc = id.clone();
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .id(SharedString::from(format!("tool-{i}")))
                                .cursor_pointer()
                                .on_click(cx.listener(move |p, _, _, cx| {
                                    p.expanded_tool =
                                        if p.expanded_tool.as_deref() == Some(idc.as_str()) {
                                            None
                                        } else {
                                            Some(idc.clone())
                                        };
                                    cx.notify();
                                }))
                                .child(status_chip(mark, name.clone(), color)),
                        )
                        .when(open, |d| {
                            let summary = done.as_ref().map(|(_, s)| s.clone()).unwrap_or_default();
                            d.child(
                                div()
                                    .p(px(6.))
                                    .rounded(px(4.))
                                    .bg(Theme::well())
                                    .text_size(px(11.))
                                    .font_family(Theme::mono_font())
                                    .text_color(Theme::text_muted())
                                    .child(truncate(input, 600))
                                    .when(!summary.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .mt(px(4.))
                                                .text_color(Theme::text())
                                                .child(truncate(&summary, 1200)),
                                        )
                                    }),
                            )
                        })
                        .into_any_element()
                }
            };
            list = list.child(el);
        }
        if self.running {
            list = list.child(
                div()
                    .text_size(px(11.))
                    .text_color(Theme::text_faint())
                    .child("Working…"),
            );
        }

        let footer = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(px(6.))
            .p(px(8.))
            .border_t_1()
            .border_color(Theme::border())
            .child(
                div()
                    .rounded(px(4.))
                    .bg(Theme::well())
                    .border_1()
                    .border_color(Theme::border_strong())
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(Theme::text_faint())
                            .child("Enter to send, Shift+Enter for a new line"),
                    )
                    .child(if self.running {
                        button("chat-stop", "Stop")
                            .on_click(cx.listener(|p, _, _, cx| p.stop(cx)))
                            .into_any_element()
                    } else {
                        primary_button("chat-send", "Send")
                            .on_click(cx.listener(|p, _, _, cx| p.submit(cx)))
                            .into_any_element()
                    }),
            );

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(Theme::panel())
            .child(header)
            .child(list)
            .child(footer)
    }
}

fn relative_w() -> gpui::Length {
    gpui::relative(0.85).into()
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}
