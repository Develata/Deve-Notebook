//! The renderer owns layout. Pixels, addresses and consent belong to one opening.
use super::*;
use crate::{Event, Shell};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use std::{
    collections::HashMap,
    io::Cursor,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

/// Body bytes, independent of any Content-Length.
pub const BODY_LIMIT: usize = 20_000_000;
const WORK: u64 = 96_000_000;
const STORED: usize = 32_000_000;
static USED: AtomicUsize = AtomicUsize::new(0);
static DECODER: Mutex<()> = Mutex::new(());
struct Bitmap(RgbaImage);
impl Drop for Bitmap {
    fn drop(&mut self) {
        USED.fetch_sub(self.0.len(), Ordering::Relaxed);
    }
}
fn decode(bytes: &[u8], width: u32, before: impl FnOnce()) -> Option<Bitmap> {
    if bytes.len() > BODY_LIMIT {
        return None;
    }
    let _one = DECODER.lock().ok()?;
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(WORK);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > WORK / 4 || decoder.total_bytes() > WORK {
        return None;
    }
    before();
    let source = DynamicImage::from_decoder(decoder).ok()?;
    let small = if w > width || h > 2048 {
        source.thumbnail(width, 2048)
    } else {
        source
    };
    let pixels = small.into_rgba8();
    USED.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
        n.checked_add(pixels.len()).filter(|v| *v <= STORED)
    })
    .ok()?;
    Some(Bitmap(pixels))
}

enum Answer {
    Redirect(String),
    Done(Option<Bitmap>),
}
/// A single authorization. Dropping its opening drops the receiving end.
pub struct ImageRequest {
    url: String,
    width: u32,
    send: mpsc::Sender<Answer>,
}
impl ImageRequest {
    /// Exact address approved on screen.
    pub fn url(&self) -> &str {
        &self.url
    }
    /// Report a new host without requesting it.
    pub fn redirect(self, url: String) {
        let _ = self.send.send(Answer::Redirect(url));
    }
    /// Decode off the main thread. Invalid data leaves a retry button.
    pub fn complete(self, bytes: &[u8]) {
        let _ = self
            .send
            .send(Answer::Done(decode(bytes, self.width, || {})));
    }
}

#[derive(Clone, PartialEq)]
struct Button {
    node: NodeId,
    id: ExternalId,
    url: String,
    rect: Rect,
    layer: usize,
    generation: u64,
}
#[derive(Default)]
pub(super) struct Images {
    buttons: [Vec<Button>; 2],
    down: Option<Button>,
    ready: HashMap<ExternalId, Bitmap>,
    redirects: HashMap<ExternalId, String>,
    pending: Option<(ExternalId, mpsc::Receiver<Answer>)>,
    request: Option<ImageRequest>,
}
/// Refuse disguised authorities and anything whose host cannot be fully shown.
fn authority(url: &str) -> Option<&str> {
    let (scheme, tail) = url.split_once("://")?;
    let host = tail.split(['/', '?', '#']).next()?;
    (matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        && !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
        && !url.contains(['\\', ' '])
        && crate::printable(url) == url)
        .then_some(host)
}
// Shape once for the exact text that will be rasterized. Never authorize
// a clipped glyph run, even if the authority alone would have fitted.
fn address_label(url: &str, space: f32, res: &mut Resources) -> (Label, bool) {
    let full = caption(url, space, res);
    let Some(host) = authority(url) else {
        return (full, false);
    };
    let end = url.find("://").unwrap() + 3 + host.len();
    let label = if full.is_cut() || url.len() > 8192 {
        if end > 8192 {
            return (full, false);
        }
        caption(&format!("{}/…", &url[..end]), space, res)
    } else {
        full
    };
    let enabled = !label.is_cut();
    (label, enabled)
}
impl Images {
    pub(super) fn enable(res: &mut Resources, doc: &Document) -> bool {
        let ids = res
            .externals(doc.id())
            .filter(|&id| {
                let Some(External {
                    kind:
                        ExternalKind::Image {
                            class: TargetClass::Web,
                            target,
                        },
                    state: ExternalState::Blocked,
                    ..
                }) = res.external(id)
                else {
                    return false;
                };
                authority(target).is_some()
            })
            .collect::<Vec<_>>();
        for &id in &ids {
            let _ = res.set_external(id, ExternalState::Wanted);
        }
        !ids.is_empty()
    }
    pub(super) fn paint(
        &mut self,
        picture: &DisplayList,
        layer: LayerInfo,
        lang: crate::Lang,
        res: &mut Resources,
        theme: Theme,
        t: Target<'_>,
    ) -> Result<(), raster::Error> {
        let Target {
            width,
            height,
            scale,
            pixels,
            ..
        } = t;
        let pane = layer.id as usize;
        let buttons = &mut self.buttons[pane];
        buttons.clear();
        let frame = layer.frame.unwrap();
        let mut clip = Rect {
            x: 0.,
            y: 0.,
            width: frame.width,
            height: frame.height,
        };
        for draw in picture.order(Layer::Content) {
            let index = match *draw {
                Draw::Clip(i) => {
                    clip = picture.rectangles()[i].rect;
                    continue;
                }
                Draw::External(i) => i,
                _ => continue,
            };
            let item = picture.externals()[index];
            let r = item.rect;
            let Some(External {
                kind:
                    ExternalKind::Image {
                        class: TargetClass::Web,
                        target,
                    },
                ..
            }) = res.external(item.id)
            else {
                continue;
            };
            let x0 = r.x.max(clip.x).max(0.);
            let y0 = r.y.max(clip.y).max(0.);
            let x1 = (r.x + r.width).min(clip.x + clip.width).min(frame.width);
            let y1 = (r.y + r.height).min(clip.y + clip.height).min(frame.height);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let bitmap = self.ready.get(&item.id).filter(|_| item.ready);
            for y in (y0 * scale).round() as u32..((y1 * scale).round() as u32).min(height) {
                for x in (x0 * scale).round() as u32..((x1 * scale).round() as u32).min(width) {
                    let k = ((y * width + x) * 4) as usize;
                    let dest = &mut pixels[k..k + 4];
                    if let Some(Bitmap(img)) = bitmap {
                        let sample = |v: u32, a: f32, size: f32, n: u32| {
                            (((v as f32 / scale - a) / size * n as f32) as u32).min(n - 1)
                        };
                        let p = img.get_pixel(
                            sample(x, r.x, r.width, img.width()),
                            sample(y, r.y, r.height, img.height()),
                        );
                        let alpha = u32::from(p[3]) * u32::from(item.opacity) / 255;
                        for i in 0..3 {
                            dest[i] = ((u32::from(p[i]) * alpha
                                + u32::from(dest[i]) * (255 - alpha))
                                / 255) as u8
                        }
                    } else {
                        dest.copy_from_slice(&theme.bar)
                    }
                }
            }
            if bitmap.is_some() || x1 - x0 < 24. || y1 - y0 < 22. {
                continue;
            }
            let url = self
                .redirects
                .get(&item.id)
                .map_or(target, String::as_str)
                .to_owned();
            let space = x1 - x0 - 12.;
            let (address, fits) = address_label(&url, space, res);
            let enabled = fits && y1 - y0 >= 48. && self.pending.is_none();
            for (text, y, ink) in [
                (address, y0 + 2., theme.body.text),
                (
                    caption(crate::msg::desktop::load(lang), space, res),
                    y0 + 26.,
                    theme.body.link,
                ),
            ] {
                if y > y0 + 2. && !enabled {
                    continue;
                }
                raster::label(
                    &text,
                    Point::new(x0 + 6., y).unwrap(),
                    ink,
                    res,
                    Target {
                        width,
                        height,
                        scale,
                        pixels,
                        layer: Layer::Content,
                    },
                )?;
            }
            if enabled {
                buttons.push(Button {
                    node: fresh(IMAGE),
                    id: item.id,
                    url,
                    layer: pane,
                    generation: layer.generation,
                    rect: Rect {
                        x: frame.x + x0,
                        y: frame.y + y0 + 22.,
                        width: space.min(72.),
                        height: 25.,
                    },
                });
            }
        }
        Ok(())
    }
}
impl Panel {
    fn image_at(&self, x: f32, y: f32) -> Option<Button> {
        self.images
            .buttons
            .iter()
            .flatten()
            .find(|b| {
                let l = self.layers[b.layer];
                let r = b.rect;
                !l.dirty
                    && l.frame.is_some()
                    && l.generation == b.generation
                    && x >= r.x
                    && x < r.x + r.width
                    && y >= r.y
                    && y < r.y + r.height
            })
            .cloned()
    }
    pub(super) fn image_nodes(&self, tree: &mut TreeUpdate) {
        for b in self.images.buttons.iter().flatten() {
            if self.layers[b.layer].generation != b.generation {
                continue;
            }
            let mut n = Node::new(Role::Button);
            n.set_label(format!(
                "{} · {}",
                crate::msg::desktop::load(self.lang),
                b.url
            ));
            n.add_action(accesskit::Action::Click);
            let px = |v: f32| f64::from(v * self.scale);
            let r = b.rect;
            n.set_bounds(accesskit::Rect::new(
                px(r.x),
                px(r.y),
                px(r.x + r.width),
                px(r.y + r.height),
            ));
            let id = b.node;
            tree.nodes[0].1.push_child(id);
            tree.nodes.push((id, n));
        }
    }
}
pub(crate) const IMAGE: u64 = 1 << 61;
impl Shell {
    /// Drain once after dispatch. No request is produced by layout.
    pub fn image_request(&mut self) -> Option<ImageRequest> {
        self.active.panel.images.request.take()
    }
    pub(crate) fn image_click(&mut self, id: u64) {
        let p = &self.active.panel;

        if let Some(b) = p.images.buttons.iter().flatten().find(|b| b.node.0 == id)
            && !p.layers[b.layer].dirty
            && p.layers[b.layer].generation == b.generation
            && p.layers[b.layer].frame.is_some()
            && (!self.side.visible || b.rect.x >= 264.)
            && !p.inside(b.rect.x, b.rect.y)
        {
            self.request_image(b.clone());
        }
    }
    pub(crate) fn image_event(&mut self, e: &Event) -> bool {
        let p = &mut self.active.panel;
        let (x, y, up) = match *e {
            Event::Press(x, y, ..) => (x, y, false),
            Event::LinkUp(x, y, _) if p.images.down.is_some() => (x, y, true),
            Event::Release | Event::Drag(..) | Event::Front(false) => {
                p.images.down = None;
                return false;
            }
            _ => return false,
        };
        let button = p.image_at(x, y).filter(|_| {
            !self.kept.open
                && (!self.side.visible || x >= 264.)
                && self.picker.is_none()
                && self.actions.edit.is_none()
                && !p.inside(x, y)
        });
        if !up {
            p.images.down = button;
            return p.images.down.is_some();
        }
        if let Some(b) = p.images.down.take()
            && Some(&b) == button.as_ref()
        {
            self.request_image(b);
        }
        true
    }
    fn request_image(&mut self, b: Button) {
        let p = &mut self.active.panel;
        if p.images.pending.is_none() {
            let (send, recv) = mpsc::channel();
            p.images.pending = Some((b.id, recv));
            p.images.request = Some(ImageRequest {
                url: b.url,
                width: ((p.viewport().width() * p.scale) as u32).clamp(1, 2048),
                send,
            });
            p.damage(PanelId::Body);
            p.damage(PanelId::Right);
        }
    }
    pub(crate) fn poll_image(&mut self) {
        let p = &mut self.active.panel;
        let Some((id, recv)) = &p.images.pending else {
            return;
        };
        let answer = match recv.try_recv() {
            Ok(a) => a,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Answer::Done(None),
        };
        let id = *id;
        p.images.pending = None;
        match answer {
            Answer::Redirect(url) if authority(&url).is_some() => {
                p.images.redirects.insert(id, url);
            }
            Answer::Done(Some(bitmap)) => {
                let size = Size::new(
                    bitmap.0.width() as f32 / p.scale,
                    bitmap.0.height() as f32 / p.scale,
                )
                .unwrap();
                if p.resources
                    .borrow_mut()
                    .set_external(id, ExternalState::Ready { size })
                    .is_ok()
                {
                    p.images.ready.insert(id, bitmap);
                }
            }
            _ => {}
        }
        p.damage(PanelId::Body);
        p.damage(PanelId::Right);
        self.active.refresh(Scroll::Keep, false);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    #[test]
    fn image_needs_presented_click() {
        fixture::window(|s| {
            fixture::load(s, "text\n\n![alt](https://example.org/test)");
            s.handle(1, Event::Mode(crate::Mode::Preview));
            fixture::present(s, PanelId::Body);
            assert!(s.image_request().is_none());
            let r = s.active.panel.images.buttons[0][0].rect;
            let (x, y) = (r.x + 3., r.y + 3.);
            s.handle(2, Event::Press(x, y, 1, false));
            s.active.panel.damage(PanelId::Body);
            s.handle(2, Event::LinkUp(x, y, false));
            assert!(s.image_request().is_none());
            fixture::present(s, PanelId::Body);
            let load = |s: &mut Shell| {
                let id = s
                    .accessibility()
                    .nodes
                    .iter()
                    .find(|(_, n)| n.label().is_some_and(|label| label.starts_with("Load · ")))
                    .unwrap()
                    .0;
                move || accesskit::ActionRequest {
                    action: accesskit::Action::Click,
                    target_tree: accesskit::TreeId::ROOT,
                    target_node: id,
                    data: None,
                }
            };
            let old = load(s);
            s.handle(3, Event::Press(x, y, 1, false));
            s.handle(3, Event::LinkUp(x, y, false));
            let job = s.image_request().unwrap();
            assert_eq!(job.url(), "https://example.org/test");
            job.redirect("https://images.example.org/a".into());
            s.poll_image();
            s.accessible_action(4, old());
            assert!(s.image_request().is_none());
            fixture::present(s, PanelId::Body);
            s.accessible_action(5, old());
            assert!(s.image_request().is_none());
            let new = load(s);
            s.accessible_action(5, new());
            assert_eq!(
                s.image_request().unwrap().url(),
                "https://images.example.org/a"
            );
        })
    }
    #[test]
    fn different_hosts_never_share_load_pixels() {
        let picture = |suffix: &str| {
            let mut result = None;
            fixture::window(|s| {
                let url = format!(
                    "https://{}.upload.wikipedia.org{suffix}/a/long/path/to/one/picture/that/does/not/fit.png",
                    "i".repeat(23)
                );
                fixture::load(s, &format!("text\n\n![alt]({url})"));
                s.handle(1, Event::Resize(1000., 700., 1.));
                s.handle(1, Event::Mode(crate::Mode::Preview));
                let p = s.panels()[PanelId::Body as usize];
                let f = p.frame.unwrap();
                let mut px = vec![0; f.width as usize * f.height as usize * 4];
                s.draw(p.id, &mut px, f.width as u32).unwrap();
                s.presented(p);
                if let Some(b) = s.active.panel.images.buttons[0].first() {
                    let id = b.node.0;
                    s.image_click(id);
                    assert_eq!(s.image_request().unwrap().url(), url);
                    result = Some(px);
                }
            });
            result
        };
        let (a, b) = (picture(""), picture(".li"));
        if let (Some(a), Some(b)) = (a, b) {
            assert!(a != b)
        }
    }
    #[test]
    fn load_requires_an_uncut_authority() {
        for host in ["wikipedia.org", "wikipedia.org.li", "wikipedia.org:65535"] {
            fixture::window(|s| {
                let mut res = s.active.panel.resources.borrow_mut();
                let mut offered = 0;
                for pad in 1..60 {
                    let prefix = format!("https://{}.upload.{host}", "i".repeat(pad));
                    let url = format!("{prefix}/a/long/path/to/one/picture/that/does/not/fit.png");
                    let (label, enabled) = address_label(&url, 268., &mut res);
                    if enabled {
                        assert!(!label.is_cut(), "{url}");
                        offered += 1;
                    }
                }
                assert!(offered < 59);
                assert!(
                    !address_label(
                        &format!("https://{}/image", "a".repeat(100)),
                        268.,
                        &mut res
                    )
                    .1
                );
            })
        }
    }
    #[test]
    fn cap_precedes_decode() {
        let gif=b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
        assert_eq!(decode(gif, 100, || {}).unwrap().0.width(), 1);
        let mut jumbo = gif.to_vec();
        jumbo[6..10].copy_from_slice(&[0x88, 0x13, 0x88, 0x13]);
        let header = ImageReader::new(Cursor::new(&jumbo))
            .with_guessed_format()
            .unwrap()
            .into_dimensions()
            .unwrap();
        assert_eq!(header, (5000, 5000));
        assert!(decode(&jumbo, 100, || panic!("decoded oversized image")).is_none());
        let mut huge = gif.to_vec();
        huge.resize(BODY_LIMIT + 1, 0);
        assert!(decode(&huge, 100, || panic!("decoded oversized body")).is_none());
    }
}
