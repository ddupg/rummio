//! Opt-in native rendering measurement with generated rows and no account access.
use super::*;
use crate::{browser::WINDOW_ROWS, regions::BEIJING};
use std::time::{Duration, Instant};

impl Workspace {
    pub(super) fn measure(window: &mut Window, cx: &mut Context<Self>) {
        let launch = Instant::now();
        cx.spawn_in(window, async move |this, cx| {
            let mut timings = vec![];
            let mut loaded = 0;
            let mut frame = 0usize;
            let mut started = Instant::now();
            loop {
                let result = cx.update(|window, cx| {
                    this.update(cx, |this, cx| {
                        if frame == 0 {
                            let id = this
                                .browser
                                .save_account(None, Provider::Tos, "Offline benchmark", &[BEIJING])
                                .unwrap();
                            let loc = this.browser.add_bucket(id, BEIJING, "generated").unwrap();
                            this.browser.open(loc);
                        }
                        let tab = this.browser.current_mut().unwrap();
                        let available = loaded - tab.start;
                        if frame <= 1 || frame.is_multiple_of(16) {
                            if available >= WINDOW_ROWS {
                                tab.clear_page();
                            }
                            let end = if frame == 0 {
                                40
                            } else {
                                (tab.start + WINDOW_ROWS).min(100_000)
                            };
                            tab.append(
                                (loaded..end)
                                    .map(|i| rummio_core::Object {
                                        name: format!("item-{i:08}.parquet"),
                                        size: Some(16384),
                                        modified: Some("2026-12-01T12:00:00Z".into()),
                                        etag: None,
                                    })
                                    .collect(),
                            );
                            loaded = end;
                        }
                        let index = (frame % 16) * tab.rows.len() / 16;
                        tab.scroll.scroll_to_item(index, ScrollStrategy::Top);
                        cx.notify();
                    })
                    .unwrap();
                    window.draw(cx).clear(cx);
                });
                if result.is_err() {
                    return;
                }
                if frame == 0 {
                    println!(
                        "first draw {:?} pid={}",
                        launch.elapsed(),
                        std::process::id()
                    );
                } else {
                    timings.push(started.elapsed());
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                started = Instant::now();
                frame += 1;
                if loaded == 100_000 && frame.is_multiple_of(16) {
                    break;
                }
            }
            timings.sort_unstable();
            println!(
                "rows={loaded} frames={frame} median={:?} p95={:?}",
                timings[timings.len() / 2],
                timings[timings.len() * 95 / 100]
            );
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let probes = this
                .update(cx, |this, cx| {
                    let probes = this
                        .browser
                        .current()
                        .unwrap()
                        .rows
                        .iter()
                        .map(std::sync::Arc::downgrade)
                        .collect::<Vec<_>>();
                    this.browser.close(this.browser.active);
                    cx.notify();
                    probes
                })
                .unwrap();
            // The current and previous display lists can retain row click callbacks.
            for _ in 0..3 {
                let _ = cx.update(|window, cx| window.draw(cx).clear(cx));
            }
            let retained = probes.iter().filter(|row| row.strong_count() > 0).count();
            println!(
                "closed generated tab, live rows={retained}/{}",
                probes.len()
            );
            assert_eq!(retained, 0);
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
    }
}
