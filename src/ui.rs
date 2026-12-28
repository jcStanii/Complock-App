use crate::{
    app::{Action, App},
    install::{self, Plan, Row},
    pack::{self, Item, Pack, SITE, Selection},
    steam,
};
use eframe::egui::{self, Color32 as Color, *};
use std::{fs, path::PathBuf, sync::atomic::Ordering};

pub const BG: Color = Color::from_gray(14);
const PANEL: Color = Color::from_gray(23);
const PANEL2: Color = Color::from_gray(36);
const LINE: Color = Color::from_gray(44);
const LINE_ON: Color = Color::from_gray(64);
const FG: Color = Color::from_gray(245);
const MUTED: Color = Color::from_gray(163);
const GOLD: Color = Color::from_rgb(217, 164, 65);
const INK: Color = Color::from_rgb(21, 18, 10);
const GREEN: Color = Color::from_rgb(74, 222, 128);
const GOOD: Color = Color::from_rgb(34, 197, 94);
const WARN: Color = Color::from_rgb(248, 113, 113);

#[derive(Clone, Copy)]
enum Face {
    Body,
    Small,
    Caps,
    Bold,
    Title,
    Big,
    Button,
}
use Face::*;

impl Face {
    fn font(self) -> FontId {
        let (size, family) = match self {
            Body => (13.0, "body"),
            Small => (11., "body"),
            Caps => (11.0, "caps"),
            Bold => (14., "bold"),
            Big => (20., "bold"),
            Title => (22.8, "bold"),
            Button => (12., "bold"),
        };
        FontId::new(size, FontFamily::Name(family.into()))
    }
}

pub fn fonts(ctx: &Context) {
    let mut defs = FontDefinitions::default();
    let win = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Fonts");
    let home = dirs::home_dir().unwrap_or_default();
    for (family, segoe, bundled) in [
        (
            "body",
            "segoeui.ttf",
            include_bytes!("../assets/fonts/selawk.ttf").as_slice(),
        ),
        (
            "bold",
            "segoeuib.ttf",
            include_bytes!("../assets/fonts/selawkb.ttf").as_slice(),
        ),
        (
            "caps",
            "seguisb.ttf",
            include_bytes!("../assets/fonts/selawksb.ttf").as_slice(),
        ),
    ] {
        let mut fallback = defs.families[&FontFamily::Proportional].clone();
        let paths = [
            win.join(segoe),
            home.join(".local/share/fonts").join(segoe),
            home.join(".fonts").join(segoe),
        ];
        let data = paths
            .iter()
            .find_map(|p| fs::read(p).ok())
            .map(FontData::from_owned)
            .unwrap_or_else(|| FontData::from_static(bundled));
        defs.font_data.insert(family.into(), data.into());
        fallback.insert(0, family.into());
        defs.families
            .insert(FontFamily::Name(family.into()), fallback);
    }
    ctx.set_fonts(defs);
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn tone(v: &str) -> Color {
    if v.starts_with('+') {
        GREEN
    } else if v.starts_with(['-', '−']) {
        WARN
    } else {
        MUTED
    }
}
fn bytes(n: u64) -> String {
    let (v, u) = if n >= 1 << 20 {
        (n as f64 / 1048576., "MB")
    } else if n >= 1024 {
        (n as f64 / 1024., "KB")
    } else {
        return format!("{n} B");
    };
    if v < 10. {
        format!("{v:.1} {u}")
    } else {
        format!("{v:.0} {u}")
    }
}

struct Canvas<'a> {
    ui: &'a Ui,
    p: Painter,
    next: u64,
    action: Option<Action>,
    active: bool,
}

impl Canvas<'_> {
    fn text(&self, x: f32, y: f32, s: &str, font: Face, color: Color) -> f32 {
        self.p
            .text(
                pos2(x.round(), y.round()),
                Align2::LEFT_TOP,
                s,
                font.font(),
                color,
            )
            .width()
            .round()
    }
    fn width(&self, s: &str, font: Face) -> f32 {
        self.p
            .layout_no_wrap(s.to_string(), font.font(), FG)
            .size()
            .x
            .round()
    }
    fn center(&self, r: Rect, s: &str, f: Face, c: Color) {
        self.p
            .text(r.center(), Align2::CENTER_CENTER, s, f.font(), c);
    }
    fn clipped(&self, r: Rect, s: &str, color: Color) {
        let mut job = egui::text::LayoutJob::simple_singleline(s.into(), Body.font(), color);
        job.wrap.max_width = r.width();
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = self.p.layout_job(job);
        self.p.galley(r.min, galley, color);
    }
    fn wrap(&self, x: f32, y: f32, w: f32, s: &str, font: Face, c: Color) -> f32 {
        if s.is_empty() {
            return 0.;
        }
        let g = self.p.layout(s.to_owned(), font.font(), c, w);
        let n = g.rows.len() as f32;
        self.p.galley(pos2(x, y), g, c);
        n * match font {
            Small => 14.,
            _ => 17.,
        } + 4.
    }
    fn hot(&mut self, r: Rect, a: Action) {
        self.next += 1;
        let r = r.intersect(self.p.clip_rect());
        if self.active
            && r.is_positive()
            && self
                .ui
                .interact(r, Id::new(("control", self.next)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
        {
            self.action = Some(a);
        }
    }
    fn link(&mut self, r: Rect, url: String) {
        self.next += 1;
        let r = r.intersect(self.p.clip_rect());
        if self.active
            && r.is_positive()
            && self
                .ui
                .interact(r, Id::new(("link", self.next)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
        {
            self.ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    }
    fn panel(&self, r: Rect, radius: u8, fill: Color, border: Color) {
        self.p.rect(
            r,
            radius,
            fill,
            Stroke::new(1_f32, border),
            StrokeKind::Inside,
        );
    }
    fn group(&self, y: f32, label: &str) -> f32 {
        self.text(22., y + 14., &label.to_uppercase(), Caps, FG);
        y + 36.
    }

    fn head(&mut self, app: &App, w: f32) {
        let n = self.text(20., 14., "CompLock", Title, FG);
        self.text(
            32. + n,
            25.,
            concat!("By jcStani  ·  ", env!("BUILD_DATE")),
            Body,
            MUTED,
        );
        let site = "deadlockconfig.com";
        let x = w - 20. - self.width(site, Body);
        self.text(x, 25., site, Body, GOLD);
        self.link(rect(x, 20., w - 14. - x, 26.), SITE.into());
        let x = 32. + self.text(20., 61., "GAME FOLDER", Caps, MUTED);
        let (path, label, c) = match &app.cit {
            Some(cit) => (steam::display_path(cit), "Change", FG),
            None => (
                "Not found. Pick the folder Steam opens with Manage › Browse local files.".into(),
                "Choose",
                WARN,
            ),
        };
        let right = w - 20. - self.width(label, Body);
        self.clipped(rect(x, 58., right - x - 16., 20.), &path, c);
        self.text(right, 58., label, Body, GOLD);
        self.hot(rect(right - 6., 54., w - right, 26.), Action::Folder);
        self.p.rect_filled(rect(0., 95., w, 1.), 0, LINE);
    }

    fn toggle(&self, point: Pos2, base: bool, on: bool) {
        if base {
            self.p.circle_stroke(point, 10., Stroke::new(2_f32, GOOD));
            self.p.add(Shape::line(
                vec![
                    point + vec2(-5., 0.),
                    point + vec2(-1., 4.),
                    point + vec2(5., -4.),
                ],
                Stroke::new(2_f32, GOOD),
            ));
        } else {
            self.p.rect_filled(
                Rect::from_center_size(point, vec2(38., 20.)),
                10,
                if on { GOOD } else { Color::from_gray(56) },
            );
            self.p.circle_filled(
                point + vec2(if on { 9. } else { -9. }, 0.),
                7.,
                if on { Color::from_gray(250) } else { MUTED },
            );
        }
    }

    fn choices(
        &mut self,
        x: f32,
        mut y: f32,
        right: f32,
        item: &Item,
        chosen: Option<&Item>,
    ) -> f32 {
        let mut cx = x;
        if !item.choice_label.is_empty() {
            cx += self.text(x, y + 8., &item.choice_label.to_uppercase(), Caps, MUTED) + 12.;
        }
        let start = cx;
        for c in &item.choice {
            let pw = self.width(&c.title, Body) + 24.;
            if cx + pw > right && cx > start {
                cx = start;
                y += 34.;
            }
            let r = rect(cx, y, pw, 29.);
            let selected = chosen.is_some_and(|v| v.id == c.id);
            self.panel(
                r,
                6,
                if selected { PANEL2 } else { Color::TRANSPARENT },
                if selected { GOLD } else { LINE },
            );
            self.center(r, &c.title, Body, if selected { FG } else { MUTED });
            self.hot(r, Action::Choose(item.id.clone(), c.id.clone()));
            cx += pw + 8.;
        }
        y += 32.;
        if let Some(c) = chosen
            && !c.text.is_empty()
        {
            y += self.wrap(x, y + 2., right - x, &c.text, Small, MUTED) + 2.;
        }
        y
    }
    fn fov(&mut self, x: f32, y: f32, f: &pack::Fov, s: &Selection) {
        let start = x + self.text(x, y + 8., "FIELD OF VIEW", Caps, MUTED) + 12.;
        let values = f.values();
        let v = s.fov.as_ref().unwrap_or(&f.default);
        let i = values.iter().position(|n| n == v).unwrap_or(0);
        for (left, rx, index) in [
            (true, start, i.checked_sub(1)),
            (false, start + 192., Some(i + 1)),
        ] {
            let r = rect(rx, y, 31., 29.);
            self.panel(r, 6, Color::TRANSPARENT, LINE);
            let next = index.and_then(|i| values.get(i));
            let dx = if left { 3. } else { -3. };
            let m = r.center();
            self.p.add(Shape::line(
                vec![m + vec2(dx, -6.), m - vec2(dx, 0.), m + vec2(dx, 6.)],
                Stroke::new(2_f32, if next.is_some() { FG } else { LINE }),
            ));
            if let Some(n) = next {
                self.hot(r, Action::Fov((n != &f.default).then(|| n.clone())));
            }
        }
        let r = rect(start + 36., y, 151., 29.);
        self.panel(r, 6, PANEL2, LINE);
        let label = if v == "0" {
            "Stock (your screen’s)".into()
        } else if v == &f.default {
            format!("{v}  (CompLock's)")
        } else {
            v.clone()
        };
        self.center(r, &label, Body, FG);
    }

    fn row(&mut self, view: &View, item: &Item, kind: Kind, at: Pos2, w: f32) -> f32 {
        let s = view.selection;
        let base = kind == Kind::Base;
        let sub = kind == Kind::Sub;
        let on = base
            || if item.id == "video" {
                s.video
            } else {
                s.enabled.contains(&item.id) || s.included(item)
            };
        let chosen = if on { s.chosen(item) } else { None };
        let pad = if sub { 11. } else { 14. };
        let left = at.x + pad;
        let x = left + 50.;
        let right = at.x + w - pad;
        let mut y = at.y + pad;
        let bg = self.p.add(Shape::Noop);
        self.toggle(pos2(left + 19.5, y + 11.5), base, on);
        let nums = if base {
            item
        } else {
            chosen.filter(|c| c.stats()).unwrap_or(item)
        };
        let mut nx = right;
        for (v, label) in [(&nums.low, "1% low"), (&nums.avg, "avg")] {
            if v.is_empty() {
                continue;
            }
            nx -= self.width(label, Small);
            self.text(nx, y + 4., label, Small, MUTED);
            nx -= self.width(v, Bold) + 4.;
            self.text(nx, y, v, Bold, if on { tone(v) } else { MUTED });
            nx -= 14.;
        }
        let mut ax = x + self.text(x, y, &item.title, Bold, if on { FG } else { MUTED }) + 10.;
        if !base {
            self.hot(
                rect(at.x, at.y, ax - at.x, pad + 25.),
                Action::Toggle(item.id.clone()),
            );
        }
        if let Some(u) = &item.updated {
            let tag = format!("UPDATED {}", u.text.to_uppercase());
            let tw = self.width(&tag, Caps) + if u.new { 24. } else { 0. };
            if ax + tw < nx {
                let tr = rect(ax, y + 1., tw, 20.);
                if u.new {
                    self.p.rect_filled(tr, 10, Color::from_rgb(43, 36, 19));
                    self.p.circle_filled(pos2(ax + 11., y + 11.), 3., GOLD);
                }
                self.text(
                    ax + if u.new { 18. } else { 0. },
                    y + 4.,
                    &tag,
                    Caps,
                    if u.new { GOLD } else { MUTED },
                );
                if pack::safe_path(&u.href) {
                    self.link(tr, format!("{SITE}{}", u.href));
                }
                ax += tw + 10.;
            }
        }
        if ax + self.width(&item.by, Small) < nx {
            self.text(ax, y + 4., &item.by, Small, MUTED);
        }
        y += 23.;
        let mut floor = y;
        let mut tw = right - x;
        let repairable = view.plan.is_some_and(|p| p.repairs.contains(&item.id));
        match view.plan.and_then(|p| p.rows.get(&item.id)) {
            Some(state) if *state == Row::Installed || (*state == Row::Changed && !repairable) => {
                let (label, color) = if *state == Row::Installed {
                    ("Installed", GREEN)
                } else {
                    ("Changed", WARN)
                };
                let width = self.width(label, Small);
                self.text(right - width, y + 2., label, Small, color);
                tw -= width + 14.;
            }
            Some(state) => {
                let label = if *state == Row::Changed {
                    "Repair"
                } else {
                    "Update"
                };
                let r = rect(right - 84., y + 1., 84., 26.);
                self.p.rect_filled(r, 6, GOLD);
                self.center(r, label, Button, INK);
                self.hot(r, Action::Update(item.id.clone()));
                tw -= 98.;
                floor = r.bottom() + 4.;
            }
            None => (),
        }
        let included = item
            .included
            .as_ref()
            .filter(|_| s.included(item) && !s.enabled.contains(&item.id))
            .and_then(|id| view.pack.option.iter().find(|o| o.id == *id))
            .map(|o| format!("Part of {}.", o.title));
        y += self.wrap(
            x,
            y,
            tw,
            included.as_deref().unwrap_or(&item.text),
            Body,
            MUTED,
        );

        if !matches!(item.id.as_str(), "cloth" | "ticklines") {
            let warn = chosen
                .map(|c| &c.warn)
                .filter(|w| !w.is_empty())
                .unwrap_or(&item.warn);
            y += self.wrap(x, y, tw, warn, Small, WARN);
        }
        y = y.max(floor);
        if !item.choice.is_empty() {
            y = self.choices(x, y + 4., right, item, chosen);
        }
        if let Some(f) = &item.fov {
            self.fov(x, y + 4., f, s);
            y += 34.;
        }
        if !item.toggles.is_empty() {
            self.text(
                left + 2.,
                y + 10.,
                &item.toggles_label.to_uppercase(),
                Caps,
                MUTED,
            );
            y += 31.;
            for child in view.pack.option.iter().filter(|o| o.group == item.toggles) {
                y = self.row(view, child, Kind::Sub, pos2(left, y), w - 2. * pad) + 6.;
            }
            y += pad - 6.;
        } else {
            y += pad - if sub { 3. } else { 2. };
        }
        let r = rect(at.x, at.y, w, y - at.y);
        let radius = if sub { 8 } else { 10 };
        self.p.set(
            bg,
            Shape::rect_filled(r, radius, if sub { BG } else { PANEL }),
        );
        self.p.rect_stroke(
            r,
            radius,
            Stroke::new(1_f32, if on && !base { LINE_ON } else { LINE }),
            StrokeKind::Inside,
        );
        y
    }

    fn list(&mut self, view: &View, area: Rect, scroll: &mut f32) {
        let previous = self.p.clone();
        self.p = self.p.with_clip_rect(area);
        let w = area.width() - 57.;
        let mouse = self.ui.input(|i| i.pointer.hover_pos());
        if self.active && mouse.is_some_and(|p| area.contains(p)) {
            *scroll = (*scroll - self.ui.input(|i| i.smooth_scroll_delta.y)).max(0.);
        }
        let y0 = area.top() + 4. - scroll.round();
        let mut y = self.group(y0, "Always in your pack");
        for item in &view.pack.base {
            y = self.row(view, item, Kind::Base, pos2(20., y), w) + 8.;
        }
        for g in &view.pack.group {
            if view
                .pack
                .base
                .iter()
                .chain(&view.pack.option)
                .any(|b| b.toggles == g.id)
            {
                continue;
            }
            let mut group = view
                .pack
                .option
                .iter()
                .filter(|o| o.group == g.id)
                .peekable();
            if group.peek().is_none() {
                continue;
            }
            y = self.group(y, &g.title);
            for o in group {
                y = self.row(view, o, Kind::Option, pos2(20., y), w) + 8.;
            }
        }
        y = self.group(y, "This PC");
        let video = Item::video();
        y = self.row(view, &video, Kind::Option, pos2(20., y), w);
        self.p = previous;
        let total = y - y0 + 18.;
        let range = (total - area.height()).max(0.);
        if range > 0. {
            let track = rect(area.right() - 17., area.top(), 17., area.height());
            self.p.rect_filled(track, 0, PANEL);
            let h = track.height() - 34.;
            let thumb = (h * area.height() / total).max(24.);
            let top = track.top() + 17. + (h - thumb) * (*scroll / range).min(1.);
            self.p.rect_filled(
                rect(track.left() + 8., top, 2., thumb),
                0,
                Color::from_gray(142),
            );
            let drag = self
                .ui
                .interact(track, Id::new("scroll"), Sense::click_and_drag());
            if self.active
                && (drag.clicked() || drag.dragged())
                && let Some(pt) = drag.interact_pointer_pos()
            {
                let offset = self.ui.data_mut(|data| {
                    *data.get_temp_mut_or_insert_with(drag.id, || {
                        let dy = pt.y - top;
                        if (0.0..thumb).contains(&dy) {
                            dy
                        } else {
                            thumb * 0.5
                        }
                    })
                });
                *scroll = (pt.y - track.top() - 17. - offset) * range / (h - thumb);
                self.ui.ctx().request_repaint();
            } else {
                self.ui.data_mut(|d| d.remove::<f32>(drag.id));
            }
        }
        if *scroll > range || *scroll < 0. {
            *scroll = scroll.clamp(0., range);
            self.ui.ctx().request_repaint();
        }
    }
}

#[derive(PartialEq)]
enum Kind {
    Base,
    Option,
    Sub,
}
struct View<'a> {
    pack: &'a Pack,
    selection: &'a Selection,
    plan: Option<&'a Plan>,
}

fn status(app: &App) -> (String, Color, &'static str, bool) {
    if app.busy {
        let text = if app.total > 0 {
            format!(
                "Working… {} of {}",
                bytes(app.progress.load(Ordering::Relaxed)),
                bytes(app.total)
            )
        } else {
            "Working…".into()
        };
        return (text, FG, "Working…", false);
    }
    if app.loading {
        return ("Checking the pack…".into(), MUTED, "Install", false);
    }
    if app.pack.is_none() {
        return ("Couldn’t load the pack.".into(), WARN, "Try again", true);
    }
    if app.cit.is_none() {
        return (
            "Deadlock's folder wasn't found. Choose it above.".into(),
            WARN,
            "Choose folder",
            true,
        );
    }
    let Some(p) = &app.plan else {
        let again = app.check_error.is_some();
        return (
            "Checking the game folder…".into(),
            MUTED,
            if again { "Try again" } else { "Checking…" },
            again,
        );
    };
    if p.changed {
        let (label, can) = if !p.current() {
            ("Apply", true)
        } else if !p.repairs.is_empty() {
            ("Repair", true)
        } else {
            ("Installed", false)
        };
        return (install::CHANGED.into(), WARN, label, can);
    }
    if p.current() {
        return ("Up to date.".into(), GREEN, "Up to date", false);
    }
    let tail = if p.bytes > 0 {
        format!("  ·  {} to download", bytes(p.bytes))
    } else {
        String::new()
    };
    if !p.installed {
        return (format!("Not installed yet.{tail}"), FG, "Install", true);
    }
    if p.pending {
        return (
            format!("Apply saves this selection in the game folder.{tail}"),
            FG,
            "Apply",
            true,
        );
    }
    let names = p
        .rows
        .iter()
        .filter(|(_, s)| **s == Row::Update)
        .map(|(id, _)| id.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    (
        format!("Updates available: {names}.{tail}"),
        FG,
        "Update all",
        true,
    )
}

pub fn draw(ui: &mut Ui, app: &mut App) {
    let (w, h) = (ui.max_rect().width(), ui.max_rect().height());
    let mut c = Canvas {
        ui,
        p: ui.painter().clone(),
        next: 0,
        action: None,
        active: !app.more && !app.busy && !app.loading && !app.confirming_removal,
    };
    c.head(app, w);
    if let Some(pack) = &app.pack {
        let view = View {
            pack,
            selection: &app.selection,
            plan: if app.busy { None } else { app.plan.as_ref() },
        };
        c.list(&view, rect(0., 96., w, h - 200.), &mut app.scroll);
    }
    let y = h - 104.;
    c.p.rect_filled(rect(0., y, w, 104.), 0, PANEL);
    c.p.rect_filled(rect(0., y, w, 1.), 0, LINE);
    if app.busy && app.total > 0 {
        let fraction = (app.progress.load(Ordering::Relaxed) as f32 / app.total as f32).min(1.);
        c.p.rect_filled(rect(0., y, w * fraction, 3.), 0, GOLD);
    }
    let (mut text, mut color, label, can) = status(app);
    let changed = app.plan.as_ref().is_some_and(|p| p.changed);
    if let Some(error) = &app.check_error {
        text = error.clone();
        color = WARN;
    } else if let Some((s, error)) = &app.note
        && (*error || !changed)
    {
        text = s.clone();
        color = if *error { WARN } else { GREEN };
    } else if !app.busy
        && !changed
        && let Some(warning) = &app.feed_warning
    {
        text = warning.clone();
        color = WARN;
    }
    let status_rect = rect(20., y + 14., w - 92., 20.);
    c.clipped(status_rect, &text, color);
    if c.width(&text, Body) > status_rect.width() {
        ui.interact(status_rect, Id::new("status"), Sense::hover())
            .on_hover_text(text);
    }
    let more = rect(w - 60., y + 8., 52., 28.);
    c.text(w - 20. - c.width("More", Body), y + 14., "More", Body, GOLD);
    if !app.busy
        && !app.confirming_removal
        && ui
            .interact(more, Id::new("more"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
    {
        app.more = !app.more;
    }
    if let Some(pack) = &app.pack {
        c.text(20., y + 44., "ESTIMATED FPS GAIN", Caps, MUTED);
        let mut x = 20.;
        for (v, label) in pack
            .estimate(&app.selection)
            .into_iter()
            .zip(["avg", "1% low"])
        {
            let number = format!("{:+.1}%", v * 100.).replace('-', "−");
            x += c.text(x, y + 58., &number, Big, tone(&number)) + 5.;
            x += c.text(x, y + 69., label, Small, MUTED) + 18.;
        }
    }
    let button = rect(w - 190., y + 44., 170., 44.);
    if can {
        c.p.rect_filled(button, 8, GOLD);
        c.hot(button, Action::Main);
    } else {
        c.panel(button, 8, PANEL2, LINE);
    }
    c.center(button, label, Bold, if can { INK } else { MUTED });
    if app.more {
        let r = rect(w - 297., y - 166., 277., 171.);
        c.panel(r, 7, PANEL2, LINE_ON);
        c.text(r.left() + 13., r.top() + 9., &app.source, Small, MUTED);
        let mut top = r.top() + 31.;
        c.active = !app.busy && !app.loading;
        for (label, enabled, action) in [
            ("Check for updates now", true, Action::Refresh),
            (
                "Open the addons folder",
                app.cit.is_some(),
                Action::OpenFolder,
            ),
            (
                "Remove CompLock from the game…",
                app.can_remove,
                Action::Remove,
            ),
            ("Open the log", true, Action::Log),
        ] {
            let row = rect(r.left() + 4., top, r.width() - 8., 33.);
            if enabled {
                if ui.rect_contains_pointer(row) {
                    c.p.rect_filled(row, 4, LINE_ON);
                }
                c.hot(row, action);
            }
            c.text(
                row.left() + 9.,
                top + 7.,
                label,
                Body,
                if enabled { FG } else { MUTED },
            );
            top += 33.;
        }
        if ui.input(|i| {
            i.key_pressed(Key::Escape)
                || i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !r.contains(p) && !more.contains(p))
        }) {
            app.more = false;
        }
    }
    if app.confirming_removal {
        let modal = Modal::new(Id::new("confirm_removal"))
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .corner_radius(10)
                    .inner_margin(20)
                    .stroke(Stroke::new(1_f32, LINE_ON)),
            )
            .show(ui.ctx(), |ui| {
                ui.set_width(356.);
                ui.label(
                    RichText::new("Remove CompLock from Deadlock?")
                        .font(Big.font())
                        .color(FG),
                );
                ui.add_space(6.);
                ui.label(
                    RichText::new("Other mods in addons will stay in place.")
                        .font(Body.font())
                        .color(MUTED),
                );
                ui.add_space(18.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let remove =
                        egui::Button::new(RichText::new("Remove").font(Bold.font()).color(INK))
                            .fill(GOLD);
                    let cancel =
                        egui::Button::new(RichText::new("Cancel").font(Body.font()).color(FG))
                            .fill(PANEL2);
                    let accepted = ui.add_sized([96., 34.], remove).clicked();
                    if ui.add_sized([96., 34.], cancel).clicked() {
                        ui.close();
                    }
                    accepted
                })
                .inner
            });
        if modal.inner || modal.should_close() {
            app.finish_removal_dialog(ui.ctx(), modal.inner);
        }
    } else if let Some(action) = c.action {
        app.action(ui.ctx(), action);
    }
}
