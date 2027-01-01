// Small floating music widget (Ctrl+Alt+E). Drag it anywhere; position is remembered.
use crate::data::*;
use crate::gfx::*;
use crate::icons;
use crate::util::*;
use windows::Win32::Foundation::*;

pub const W: f32 = 320.0;
pub const H: f32 = 176.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum WAct {
    Prev,
    PlayPause,
    Next,
    Close,
    Seek,
}

pub struct Widget {
    pub hwnd: HWND,
    pub scale: f32,
    surf: Option<Surface>,
    pub hovered: bool,
    pub hover_act: Option<WAct>,
    regions: Vec<(R, WAct)>,
    pub press: Option<WAct>,
    pub dirty: bool,
}

impl Widget {
    pub fn new(hwnd: HWND, scale: f32) -> Widget {
        Widget { hwnd, scale, surf: None, hovered: false, hover_act: None, regions: vec![], press: None, dirty: true }
    }
    pub fn px(&self) -> (i32, i32) {
        ((W * self.scale).ceil() as i32, (H * self.scale).ceil() as i32)
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<WAct> {
        self.regions.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }
    pub fn region(&self, a: WAct) -> Option<R> {
        self.regions.iter().find(|(_, x)| *x == a).map(|(r, _)| *r)
    }
    pub fn card_h(d: &Data) -> f32 {
        if chips(d).is_empty() { 132.0 } else { 160.0 }
    }
    /// true if (x, y) is on the card (not the transparent margin)
    pub fn on_card(&self, x: f32, y: f32, d: &Data) -> bool {
        R::new(8.0, 8.0, W - 16.0, Self::card_h(d)).contains(x, y)
    }

    pub fn render(&mut self, d: &Data, g: &Gfx) {
        self.dirty = false;
        let (pw, ph) = self.px();
        if self.surf.as_ref().map(|s| s.w != pw as u32 || s.h != ph as u32).unwrap_or(true) {
            self.surf = g.surface(pw as u32, ph as u32);
        }
        let Some(surf) = self.surf.take() else { return };
        g.begin(&surf, self.scale);
        self.regions.clear();
        let card = R::new(8.0, 8.0, W - 16.0, Self::card_h(d));
        for i in 0..6 {
            let gr = i as f32 * 2.5;
            g.rrect(R::new(card.x - gr + 3.0, card.y + 5.0 - gr * 0.3, card.w + gr * 2.0 - 6.0, card.h + gr * 1.3), 22.0 + gr, C(0.0, 0.0, 0.0, 0.04));
        }
        let geom = g.rrect_geom(card, 22.0);
        g.push_layer(geom.as_ref(), 1.0);
        g.rect(card, C(18.0 / 255.0, 20.0 / 255.0, 26.0 / 255.0, 0.92));
        if let Some(a) = &d.art {
            // blurred album art background: a 6x6 copy stretched with a smooth filter
            g.image_cover(&a.small, 6.0, 6.0, card.grow(30.0), 0.0, 0.85, true);
            g.rect(card, C(0.0, 0.0, 0.0, 0.45));
        }
        g.pop_layer();
        g.rrect_stroke(card, 22.0, WHITE.a(0.12), 1.0);

        let inner = R::new(card.x + 12.0, card.y + 12.0, card.w - 24.0, 108.0);
        let art_r = R::new(inner.x, inner.y + (inner.h - 76.0) / 2.0, 76.0, 76.0);
        let s = if d.media.playing { 1.0 } else { 0.93 };
        let ar = R::new(art_r.x + 38.0 * (1.0 - s), art_r.y + 38.0 * (1.0 - s), 76.0 * s, 76.0 * s);
        match &d.art {
            Some(a) => g.image_cover(&a.bmp, a.w, a.h, ar, 14.0, 1.0, true),
            None => {
                g.rrect(ar, 14.0, WHITE.a(0.08));
                g.icon(&icons::music(), ar.x + ar.w / 2.0 - 14.0, ar.y + ar.h / 2.0 - 14.0, 28.0);
            }
        }
        let rx = inner.x + 76.0 + 12.0;
        let rw = inner.x + inner.w - rx;
        let title = if d.media.active { if d.media.title.is_empty() { d.t("unknown") } else { d.media.title.clone() } } else { d.t("nothing") };
        g.text(&title, R::new(rx, inner.y + 10.0, rw - 14.0, 18.0), &f(13.0, 700), WHITE, Align::L);
        if !d.media.artist.is_empty() && d.media.active {
            g.text(&d.media.artist, R::new(rx, inner.y + 28.0, rw, 16.0), &f(11.5, 400), WHITE.a(0.65), Align::L);
        }
        let pos = d.media_pos();
        let dur = d.media.dur;
        let ty = inner.y + 54.0;
        g.rrect(R::new(rx, ty, rw, 3.0), 1.5, WHITE.a(0.2));
        if dur > 0.0 {
            g.rrect(R::new(rx, ty, (rw * (pos / dur) as f32).clamp(0.0, rw), 3.0), 1.5, WHITE);
            if d.media.can_seek {
                self.regions.push((R::new(rx, ty - 6.0, rw, 15.0), WAct::Seek));
            }
        }
        let cy = ty + 26.0;
        let tf = f(10.0, 400);
        g.text(&fmt_secs(pos), R::new(rx, cy - 8.0, 40.0, 16.0), &tf, WHITE.a(0.6), Align::L);
        g.text(&if dur > 0.0 { fmt_secs(dur) } else { String::new() }, R::new(rx + rw - 40.0, cy - 8.0, 40.0, 16.0), &tf, WHITE.a(0.6), Align::Rt);
        let mid = rx + rw / 2.0;
        let pp = if d.media.playing { icons::pause() } else { icons::play() };
        self.btn(g, WAct::Prev, R::new(mid - 15.0 - 34.0, cy - 13.0, 26.0, 26.0), &icons::prev(), 20.0);
        self.btn(g, WAct::PlayPause, R::new(mid - 15.0, cy - 15.0, 30.0, 30.0), &pp, 26.0);
        self.btn(g, WAct::Next, R::new(mid + 15.0 + 8.0, cy - 13.0, 26.0, 26.0), &icons::next(), 20.0);
        // status chips
        let cs = chips(d);
        if !cs.is_empty() {
            let mut x = card.x + 12.0;
            let y = card.y + card.h - 30.0;
            let ft = f(11.0, 400);
            for (label, dot) in cs {
                let w = g.measure(&label, &ft) + if dot.is_some() { 27.0 } else { 16.0 };
                if x + w > card.x + card.w - 12.0 {
                    break;
                }
                g.rrect(R::new(x, y, w, 19.0), 9.5, WHITE.a(0.12));
                let mut tx = x + 8.0;
                if let Some(c) = dot {
                    g.circle(tx + 3.0, y + 9.5, 3.0, c);
                    tx += 11.0;
                }
                g.text(&label, R::new(tx, y, w - (tx - x) - 6.0, 19.0), &ft, WHITE, Align::L);
                x += w + 6.0;
            }
        }
        if self.hovered {
            let r = R::new(card.x + card.w - 26.0, card.y + 6.0, 20.0, 20.0);
            self.regions.push((r, WAct::Close));
            let a = if self.hover_act == Some(WAct::Close) { 1.0 } else { 0.55 };
            g.push_layer(None, a);
            g.icon(&icons::close(), r.x + 4.0, r.y + 4.0, 12.0);
            g.pop_layer();
        }
        g.present_keep(self.hwnd, &surf);
        self.surf = Some(surf);
    }

    fn btn(&mut self, g: &Gfx, a: WAct, r: R, svg: &str, size: f32) {
        self.regions.push((r, a));
        let hov = self.hover_act == Some(a);
        let saved = g.save();
        if hov {
            g.scale_at(1.12, r.x + r.w / 2.0, r.y + r.h / 2.0);
        }
        g.push_layer(None, if hov { 1.0 } else { 0.85 });
        g.icon(svg, r.x + (r.w - size) / 2.0, r.y + (r.h - size) / 2.0, size);
        g.pop_layer();
        g.restore(saved);
    }
}

fn chips(d: &Data) -> Vec<(String, Option<C>)> {
    let mut c = vec![];
    if let Some(m) = &d.mic {
        c.push((format!("{} · {}", pretty_app(&m.app), fmt_long(now_ms() - m.since)), Some(C::hex(0x30d158))));
    }
    if d.cam.is_some() {
        c.push((d.t("cam"), Some(C::hex(0x30d158))));
    }
    if d.screen.is_some() {
        c.push((d.t("share"), Some(C::hex(0x0a84ff))));
    }
    for b in d.bt.iter().take(2) {
        c.push((match b.level {
            Some(l) => format!("{} · {}%", b.name, l),
            None => b.name.clone(),
        }, None));
    }
    c
}
