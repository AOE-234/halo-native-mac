//! An isolated bitmap context makes the veiled skies and scaled map tiles while the menu is idle.
//! The collector is bounded and every result is addressed by source and display dimensions.
use super::{
    Rect,
    bitmap::{Image, raster},
    native::*,
};
use crate::{Room, ScreenPage};
use objc2::{AnyThread, rc::autoreleasepool};
use objc2_app_kit::NSImage;
use objc2_foundation::NSURL;
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::mpsc::{Receiver, Sender, channel},
};
#[derive(Clone, PartialEq, Eq)]
struct Job {
    key: String,
    w: usize,
    h: usize,
}
pub(super) struct Prepared {
    send: Sender<Vec<Job>>,
    ready: Receiver<(Job, Image)>,
    kept: VecDeque<(Job, Image)>,
    wanted: Vec<Job>,
    size: (usize, usize),
    previous: Option<(usize, usize, usize, usize, ScreenPage, usize, crate::Shelf)>,
}
fn make(job: &Job, files: &HashMap<String, String>, dir: &std::path::Path) -> Option<Image> {
    let key = &job.key;
    if let Some(key) = key.strip_prefix("source ") {
        return super::sources::decode(&dir.join(files.get(key)?));
    }
    let tile = key.strip_prefix("tile ");
    let loading = key.strip_prefix("loading ");
    let name = tile.or(loading).unwrap_or("backdrop");
    let path = dir.join(files.get(name)?);
    let url = NSURL::from_file_path(path)?;
    let source = NSImage::initWithContentsOfURL(NSImage::alloc(), &url)?;
    let f = Rect::new(0., 0., job.w as f64, job.h as f64);
    raster(f, 1., || {
        fill(f, INK, 0.);
        draw_image(&source, f, false, 1., 0.5, None);
        if loading.is_some() {
            gradient(f, INK.alpha(0.1), INK.alpha(0.75));
            gradient(
                Rect::new(0., f.height * 0.5, f.width, f.height * 0.5),
                INK.alpha(0.),
                INK.alpha(0.96),
            );
            gradient(
                Rect::new(0., 0., f.width, f.height * 0.26),
                INK.alpha(0.64),
                INK.alpha(0.),
            );
        } else if tile.is_none() {
            let (a, b) = if key.is_empty() {
                (0.42, 0.86)
            } else {
                (0.24, 0.75)
            };
            gradient(f, INK.alpha(a), INK.alpha(b));
        }
    })
}
impl Prepared {
    pub(super) fn new(dir: PathBuf, files: HashMap<String, String>) -> Self {
        let (send, work) = channel::<Vec<Job>>();
        let (done, ready) = channel();
        std::thread::spawn(move || {
            let mut todo = vec![];
            loop {
                if todo.is_empty() {
                    let Ok(batch) = work.recv() else { break };
                    todo = batch;
                }
                while let Ok(batch) = work.try_recv() {
                    todo = batch;
                }
                let Some(job) = todo.pop() else { continue };
                let image = autoreleasepool(|_| make(&job, &files, &dir));
                if let Some(image) = image
                    && done.send((job, image)).is_err()
                {
                    break;
                }
            }
        });
        Self {
            send,
            ready,
            kept: VecDeque::new(),
            wanted: vec![],
            size: (0, 0),
            previous: None,
        }
    }
    pub(super) fn get(&self, key: &str) -> Option<&Image> {
        self.kept
            .iter()
            .find(|(j, _)| j.key == key && (j.key.starts_with("tile ") || (j.w, j.h) == self.size))
            .map(|(_, i)| i)
    }
    pub(super) fn refresh(
        &mut self,
        room: &Room,
        w: usize,
        h: usize,
        images: &mut super::sources::Sources,
        files: &HashMap<String, String>,
    ) -> bool {
        let p = &room.plan;
        let page = room.cursor / 12;
        let key = (
            p.game_id, p.mode_id, p.rule_id, p.map_id, room.page, page, room.shelf,
        );
        let mut prune = self.previous.as_ref() != Some(&key) || self.size != (w, h);
        if prune {
            self.previous = Some(key);
            self.size = (w, h);
            let mut jobs = vec![
                Job {
                    key: "couch".into(),
                    w,
                    h,
                },
                Job {
                    key: String::new(),
                    w,
                    h,
                },
                Job {
                    key: format!("loading loading-{}", p.key()),
                    w,
                    h,
                },
            ];
            let grid = matches!(room.page,ScreenPage::Chooser(f) if room.is_grid(f));
            let maps = if grid {
                room.shown_maps()
            } else {
                (0..p.map_count()).collect()
            };
            let start = if grid {
                page * 12
            } else {
                (p.selected(p.map_field()) + 1) / 12 * 12
            };
            for &i in maps.iter().skip(start.saturating_sub(1)).take(26) {
                if let Some(id) = p.key_of(i) {
                    jobs.push(Job {
                        key: format!("tile {id}"),
                        w: 864,
                        h: 390,
                    });
                }
            }
            self.wanted = jobs.clone();
            jobs.retain(|j| !self.kept.iter().any(|(k, _)| k == j));
            jobs.extend(images.plan(room, files).into_iter().map(|name| Job {
                key: format!("source {name}"),
                w: 0,
                h: 0,
            }));
            jobs.reverse();
            let _ = self.send.send(jobs);
        }
        let mut repaint = false;
        while let Ok((job, img)) = self.ready.try_recv() {
            if let Some(key) = job.key.strip_prefix("source ") {
                images.accept(key, img);
                continue;
            }
            if !self.wanted.contains(&job) || self.kept.iter().any(|(k, _)| k == &job) {
                continue;
            }
            let tile = job.key.starts_with("tile ");
            repaint |= if tile {
                matches!(room.page,ScreenPage::Chooser(f) if room.is_grid(f))
            } else if room.in_game {
                job.key.starts_with("loading ")
            } else if room.page == ScreenPage::Lobby || room.inspecting() {
                job.key == "couch"
            } else {
                job.key.is_empty()
            };
            self.kept.push_front((job, img));
            prune = true;
        }
        if !prune {
            return false;
        }
        let mut tiles = 0;
        let mut skies = 0;
        self.kept.retain(|(j, _)| {
            if self.wanted.contains(j) {
                return true;
            }
            if j.key.starts_with("tile ") {
                tiles += 1;
                tiles <= 12
            } else {
                skies += 1;
                skies <= 1
            }
        });
        repaint
    }
}
