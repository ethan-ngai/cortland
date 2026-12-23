//! What changed between two frames of one window, shared by Cortland's renderers.
//!
//! A renderer keeps the pixels under what is painted on top of Liquid Glass:
//! the *base*. The rest of a frame, such as the player's controls over its own
//! glass, is drawn over a copy of the base every time, so it can animate
//! without the glass sampling the page again.
//!
//! The base is redrawn only inside the *damage*: where a primitive came, went
//! or changed. Each primitive is reduced to a hash of its instance data and
//! the pixels it may touch. Repainting a rectangle from a clear yields the
//! pixels of a whole frame there, because it draws the same primitives in the
//! same order. Glass also reads pixels around itself as they were before it
//! was painted, so damage that touches what a surface reads grows to cover
//! all of it.
use gpui::{
    AtlasTextureId, Bounds, ContentMask, PaintedPath, PathCurve, PathPaint, PathTile, Quad,
    ScaledPixels, Scene, TransformationMatrix,
};
use std::ops::Range;

/// Left, top, right and bottom in whole device pixels.
pub(crate) type Rect = [i32; 4];

const KINDS: usize = 8;
pub(crate) const SHADOWS: usize = 0;
pub(crate) const QUADS: usize = 1;
pub(crate) const PATHS: usize = 2;
pub(crate) const UNDERLINES: usize = 3;
pub(crate) const MONOCHROME: usize = 4;
pub(crate) const SUBPIXEL: usize = 5;
pub(crate) const POLYCHROME: usize = 6;
pub(crate) const NATIVE_VIEWS: usize = 7;
/// Opaque rectangles above the base. Renderers lay these down first, where
/// glass in the base can see them.
const COVERS: usize = 8;

/// More rectangles than this are joined where that adds the least area.
const MAX_RECTS: usize = 6;
/// Whole frames drawn between comparisons once most of the window keeps
/// changing, as while scrolling.
const BUSY_FRAMES: u32 = 6;
/// Changes further apart than this in a list are not matched up.
const RESYNC: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Item {
    key: u64,
    order: u32,
    reach: Rect,
}

#[derive(Debug, PartialEq)]
enum Change {
    /// Repaint these disjoint rectangles of the base. None: it is unchanged.
    Rects(Vec<Rect>),
    /// Too much changed, or the scene cannot be compared.
    Whole,
}

pub(crate) fn intersects(a: Rect, b: Rect) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

pub(crate) fn union(a: Rect, b: Rect) -> Rect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn area(r: Rect) -> i64 {
    i64::from((r[2] - r[0]).max(0)) * i64::from((r[3] - r[1]).max(0))
}

fn contains(outer: Rect, inner: Rect) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && outer[2] >= inner[2] && outer[3] >= inner[3]
}

fn pixels(bounds: &Bounds<ScaledPixels>, grow: f32, mask: &ContentMask<ScaledPixels>) -> Rect {
    let mask = &mask.bounds;
    // Float to integer casts saturate, so unbounded masks stay valid.
    [
        (bounds.left().0 - grow).max(mask.left().0).floor() as i32,
        (bounds.top().0 - grow).max(mask.top().0).floor() as i32,
        (bounds.right().0 + grow).min(mask.right().0).ceil() as i32,
        (bounds.bottom().0 + grow).min(mask.bottom().0).ceil() as i32,
    ]
}

/// The whole pixels that `bounds` touches.
pub(crate) fn outer(bounds: &Bounds<ScaledPixels>) -> Rect {
    pixels(bounds, 0., &ContentMask { bounds: *bounds })
}

fn clip(r: Rect, view: Rect) -> Rect {
    [
        r[0].max(view[0]),
        r[1].max(view[1]),
        r[2].min(view[2]),
        r[3].min(view[3]),
    ]
}

/// Where a transformed sprite lands, reading the matrix by rows and by columns
/// so the box holds for either shader convention.
fn transformed(bounds: &Bounds<ScaledPixels>, t: &TransformationMatrix) -> Bounds<ScaledPixels> {
    let m = t.rotation_scale;
    if m == [[1.0, 0.0], [0.0, 1.0]] && t.translation == [0.0, 0.0] {
        return *bounds;
    }
    let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
    for x in [bounds.left().0, bounds.right().0] {
        for y in [bounds.top().0, bounds.bottom().0] {
            for (px, py) in [
                (m[0][0] * x + m[0][1] * y, m[1][0] * x + m[1][1] * y),
                (m[0][0] * x + m[1][0] * y, m[0][1] * x + m[1][1] * y),
            ] {
                let p = [px + t.translation[0], py + t.translation[1]];
                for axis in 0..2 {
                    low[axis] = low[axis].min(p[axis]);
                    high[axis] = high[axis].max(p[axis]);
                }
            }
        }
    }
    Bounds::from_corners(
        gpui::point(ScaledPixels(low[0]), ScaledPixels(low[1])),
        gpui::point(ScaledPixels(high[0]), ScaledPixels(high[1])),
    )
}

fn path_pixels(path: &PaintedPath) -> Rect {
    pixels(&path.painted_bounds(), 1., path.content_mask())
}

fn mix(hash: u64, word: u64) -> u64 {
    let wide = u128::from(hash ^ word) * 0x9e37_79b9_7f4a_7c15;
    (wide as u64) ^ ((wide >> 64) as u64) ^ word.rotate_left(23)
}

/// Hashes the instance data the shaders read, after `skip` leading words.
pub(crate) fn hash<T: Copy>(seed: u64, value: &T, skip: usize) -> u64 {
    const { assert!(align_of::<T>() == 4 && size_of::<T>().is_multiple_of(4)) }
    // SAFETY: GPUI's instance types are repr(C) without padding, since both
    // the renderers upload them as bytes. The words lie within `value`.
    let words = unsafe {
        std::slice::from_raw_parts((&raw const *value).cast::<u32>(), size_of::<T>() / 4)
    };
    words[skip..].chunks(2).fold(seed, |hash, pair| {
        let low = u64::from(pair[0]);
        let high = pair.get(1).map_or(0, |word| u64::from(*word));
        mix(hash, low | high << 32)
    })
}

fn opaque_rectangle(quad: &Quad) -> bool {
    quad.background
        .as_solid()
        .is_some_and(|color| color.a >= 1.0)
        && quad.corner_radii == Default::default()
        && quad.border_widths == Default::default()
}

/// A glass quad and what painting it depends on beyond its own instance data.
#[derive(Clone, Copy)]
pub(crate) struct Glass {
    pub(crate) index: usize,
    /// The pixels it samples.
    pub(crate) reads: Rect,
    /// The scale of the wide blur, which the first tinted quad of a run sets.
    pub(crate) scale: f32,
    /// Identifies the quads before it in its run that it covers without seeing
    /// them, because a run of glass samples the frame as it was before the run.
    pub(crate) unseen: u64,
}

/// Reads the version of an atlas texture's contents: a freed place can be
/// given to another image under the same tile. `None` for a texture whose
/// contents change without notice.
pub(crate) type Versions<'a> = &'a mut dyn FnMut(AtlasTextureId) -> Option<u64>;

#[derive(Default)]
struct Paths {
    paints: Vec<PathPaint>,
    curves: Vec<PathCurve>,
    tiles: Vec<PathTile>,
}

/// Where an item comes in the painting sequence.
fn position(kind: usize, index: usize, item: &Item) -> u64 {
    u64::from(item.order) << 32 | (kind as u64) << 28 | index as u64
}

/// The primitives of one scene, reduced for comparison.
#[derive(Default)]
struct Snapshot {
    kinds: [Vec<Item>; KINDS],
    /// Whether each of `kinds` is painted over the base.
    over: [Vec<bool>; KINDS],
    /// What the base holds, by kind and then the covers.
    base: [Vec<Item>; KINDS + 1],
    /// Differs between frames, for sprites that must never match.
    stamp: u64,
}

impl Snapshot {
    /// Reduces `scene`. Returns whether it can be compared at all: a scroll
    /// layer's tiles and a video surface show new pixels under unchanged
    /// primitives.
    fn read(&mut self, scene: &Scene, view: Rect, versions: Versions) -> bool {
        for kind in &mut self.kinds {
            kind.clear();
        }
        if !scene.surfaces.is_empty() || scene.layers.frames.iter().any(|f| f.tile_size != 0) {
            return false;
        }
        let stamp = self.stamp;
        let [
            shadows,
            quads,
            paths,
            underlines,
            monochrome,
            subpixel,
            polychrome,
            native_views,
        ] = &mut self.kinds;
        let reach = |bounds: &Bounds<ScaledPixels>, grow, mask: &ContentMask<ScaledPixels>| {
            clip(pixels(bounds, grow, mask), view)
        };
        shadows.extend(scene.shadows.iter().map(|p| Item {
            key: hash(SHADOWS as u64, p, 1),
            order: p.order,
            reach: reach(&p.bounds, 0., &p.content_mask),
        }));
        quads.extend(scene.quads.iter().map(|p| Item {
            key: hash(QUADS as u64, p, 1),
            order: p.order,
            reach: reach(&p.bounds, 0., &p.content_mask),
        }));
        let mut parts = Paths::default();
        paths.extend(scene.paths.iter().map(|path| {
            parts.paints.clear();
            parts.curves.clear();
            parts.tiles.clear();
            path.append_to(&mut parts.paints, &mut parts.curves, &mut parts.tiles);
            let mut key = PATHS as u64;
            for paint in &parts.paints {
                key = hash(key, paint, 0);
            }
            for curve in &parts.curves {
                key = hash(key, curve, 0);
            }
            for tile in &parts.tiles {
                key = hash(key, tile, 0);
            }
            Item {
                key,
                order: gpui::painted_path_key(path).0,
                reach: clip(path_pixels(path), view),
            }
        }));
        underlines.extend(scene.underlines.iter().map(|p| Item {
            key: hash(UNDERLINES as u64, p, 2),
            order: p.order,
            reach: reach(&p.bounds, 1., &p.content_mask),
        }));

        // Sprites come in runs from one texture.
        let mut last = None;
        let mut version = |id: AtlasTextureId| match last {
            Some((seen, version)) if seen == id => version,
            _ => {
                let version = versions(id).unwrap_or(u64::MAX - stamp);
                last = Some((id, version));
                version
            }
        };
        // SpriteAnimationId indexes the scene and is ignored by the shaders.
        monochrome.extend(scene.monochrome_sprites.iter().map(|p| Item {
            key: hash(mix(MONOCHROME as u64, version(p.tile.texture_id)), p, 2),
            order: p.order,
            reach: reach(
                &transformed(&p.bounds, &p.transformation),
                1.,
                &p.content_mask,
            ),
        }));
        subpixel.extend(scene.subpixel_sprites.iter().map(|p| Item {
            key: hash(mix(SUBPIXEL as u64, version(p.tile.texture_id)), p, 2),
            order: p.order,
            reach: reach(
                &transformed(&p.bounds, &p.transformation),
                1.,
                &p.content_mask,
            ),
        }));
        let mut comparable = true;
        polychrome.extend(scene.polychrome_sprites.iter().map(|p| {
            let id = p.tile.texture_id;
            let seed = match rounded_clip(scene, id) {
                Some(child) => {
                    let mut inner = Snapshot::default();
                    comparable &= inner.read(child, view, &mut |id| Some(version(id)));
                    inner.key(child)
                }
                None => version(id),
            };
            Item {
                key: hash(mix(POLYCHROME as u64, seed), p, 2),
                order: p.order,
                reach: reach(&p.bounds, 0., &p.content_mask),
            }
        }));
        native_views.extend(scene.native_views.iter().map(|p| Item {
            key: hash(hash(NATIVE_VIEWS as u64, &p.bounds, 0), &p.content_mask, 0),
            order: p.order,
            reach: reach(&p.bounds, 0., &p.content_mask),
        }));
        comparable
    }

    /// Sorts the primitives into the base and what is painted over it.
    ///
    /// A primitive goes over the base when it lies on a glass surface and
    /// nothing that stays in the base covers or reads any of it later.
    fn split(&mut self, scene: &Scene, glass: &[Glass]) {
        for (over, items) in self.over.iter_mut().zip(&self.kinds) {
            over.clear();
            over.resize(items.len(), false);
        }
        for &Glass { index: surface, .. } in glass {
            let below = position(QUADS, surface, &self.kinds[QUADS][surface]);
            let pane = self.kinds[QUADS][surface].reach;
            let mut last = below;
            for &Glass {
                index: other,
                reads,
                ..
            } in glass
            {
                if intersects(reads, pane) {
                    last = last.max(position(QUADS, other, &self.kinds[QUADS][other]));
                }
            }
            for (kind, items) in self.kinds.iter().enumerate() {
                for (index, item) in items.iter().enumerate().rev() {
                    let at = position(kind, index, item);
                    if at <= last {
                        break;
                    }
                    if intersects(item.reach, pane) && !contains(pane, item.reach) {
                        last = at;
                        break;
                    }
                }
            }
            for (kind, (items, over)) in self.kinds.iter().zip(&mut self.over).enumerate() {
                for (index, item) in items.iter().enumerate().rev() {
                    if position(kind, index, item) <= last {
                        break;
                    }
                    over[index] |= contains(pane, item.reach);
                }
            }
        }
        for (kind, base) in self.base[..KINDS].iter_mut().enumerate() {
            base.clear();
            let over = self.over[kind].iter();
            base.extend(
                self.kinds[kind]
                    .iter()
                    .zip(over)
                    .filter(|(_, over)| !**over)
                    .map(|(item, _)| *item),
            );
        }
        let covers = &mut self.base[COVERS];
        covers.clear();
        for ((quad, item), over) in scene
            .quads
            .iter()
            .zip(&self.kinds[QUADS])
            .zip(&self.over[QUADS])
        {
            if *over && opaque_rectangle(quad) {
                covers.push(*item);
            }
        }
    }

    /// One hash of everything a rounded clip's scene paints.
    fn key(&self, scene: &Scene) -> u64 {
        let mut key = 0;
        // The clip's vertical radii travel in a frame of its scene.
        for frame in &scene.layers.frames {
            key = hash(mix(key, u64::from(frame.key.0)), &frame.background, 0);
        }
        for kind in &self.kinds {
            key = mix(key, kind.len() as u64);
            for item in kind {
                key = mix(mix(key, item.key), u64::from(item.order));
            }
        }
        key
    }
}

/// The scene behind a sprite that stands for a rounded clip.
fn rounded_clip(scene: &Scene, id: AtlasTextureId) -> Option<&Scene> {
    let key = id.index.checked_sub(0xF000_0000)?;
    (id.index >= 0xF100_0000)
        .then(|| {
            scene
                .layers
                .frames
                .iter()
                .find(|frame| frame.key.0 == key && frame.tile_size == 0)
        })
        .flatten()?
        .content
        .scene()
}

/// Disjoint rectangles covering everything pushed.
struct Region {
    rects: Vec<Rect>,
}

impl Region {
    fn push(&mut self, mut rect: Rect) {
        if area(rect) == 0 || self.rects.iter().any(|r| contains(*r, rect)) {
            return;
        }
        while let Some(at) = self.rects.iter().position(|r| intersects(*r, rect)) {
            rect = union(rect, self.rects.swap_remove(at));
        }
        self.rects.push(rect);
        if self.rects.len() > MAX_RECTS {
            let mut best = (i64::MAX, 0, 1);
            for a in 0..self.rects.len() {
                for b in a + 1..self.rects.len() {
                    let (x, y) = (self.rects[a], self.rects[b]);
                    best = best.min((area(union(x, y)) - area(x) - area(y), a, b));
                }
            }
            let joined = union(
                self.rects.swap_remove(best.2),
                self.rects.swap_remove(best.1),
            );
            self.push(joined);
        }
    }

    fn area(&self) -> i64 {
        self.rects.iter().map(|r| area(*r)).sum()
    }
}

/// The last base's primitives, to compare the next with.
#[derive(Default)]
pub(crate) struct History {
    now: Snapshot,
    glass: Vec<Glass>,
    last: Snapshot,
    view: Rect,
    known: bool,
    orders: Vec<[(u32, u8, u32); 2]>,
}

impl History {
    fn forget(&mut self) {
        self.known = false;
    }

    /// Whether the last scene could be reduced, so it can be drawn in portions.
    fn known(&self) -> bool {
        self.known
    }

    /// Compares the base of `scene` with the last one. `find` lists the glass
    /// quads that paint anything.
    fn update(
        &mut self,
        scene: &Scene,
        [width, height]: [u32; 2],
        versions: Versions,
        find: impl FnOnce(&Scene) -> Vec<Glass>,
    ) -> Change {
        let view = [0, 0, width as i32, height as i32];
        std::mem::swap(&mut self.now, &mut self.last);
        self.now.stamp = self.last.stamp + 1;
        let comparable = self.now.read(scene, view, versions);
        let known = self.known && self.view == view;
        self.known = comparable;
        self.view = view;
        self.glass.clear();
        if comparable {
            self.glass = find(scene);
            for glass in &mut self.glass {
                let item = &mut self.now.kinds[QUADS][glass.index];
                glass.reads = clip(union(glass.reads, item.reach), view);
                let scale = u64::from(glass.scale.to_bits());
                item.key = mix(mix(item.key, scale), glass.unseen);
            }
            self.now.split(scene, &self.glass);
        }
        if !known || !comparable {
            return Change::Whole;
        }
        let limit = area(view) / 2;
        let Some(mut region) = self
            .compare(false, limit)
            .or_else(|| self.compare(true, limit))
        else {
            return Change::Whole;
        };
        // Glass over damage repaints from what lies under it, so the damage
        // takes in all it reads, which can reach other glass in turn.
        loop {
            let grown = self.glass.iter().map(|glass| glass.reads).find(|g| {
                region.rects.iter().any(|r| intersects(*r, *g))
                    && !region.rects.iter().any(|r| contains(*r, *g))
            });
            let Some(grown) = grown else { break };
            region.push(grown);
        }
        if region.area() > limit {
            return Change::Whole;
        }
        Change::Rects(region.rects)
    }

    /// The pixels touched by what came, went or changed. `None` when that is
    /// more than `limit`, or when kept primitives now paint in another order.
    /// With `strict`, a primitive of another draw order counts as changed.
    fn compare(&mut self, strict: bool, limit: i64) -> Option<Region> {
        let mut region = Region { rects: Vec::new() };
        self.orders.clear();
        let mut reordered = false;
        for (kind, (old, new)) in self.last.base.iter().zip(&self.now.base).enumerate() {
            let same = |a: &Item, b: &Item| {
                a.key == b.key && a.reach == b.reach && (!strict || a.order == b.order)
            };
            let (mut i, mut j) = (0, 0);
            while i < old.len() || j < new.len() {
                if let (Some(a), Some(b)) = (old.get(i), new.get(j))
                    && same(a, b)
                {
                    reordered |= a.order != b.order;
                    self.orders.push([
                        (a.order, kind as u8, i as u32),
                        (b.order, kind as u8, j as u32),
                    ]);
                    i += 1;
                    j += 1;
                    continue;
                }
                // Skip past the shortest run of insertions or removals.
                let next = (1..RESYNC).find_map(|step| {
                    let matches = |i: usize, j: usize| {
                        matches!((old.get(i), new.get(j)), (Some(a), Some(b)) if same(a, b))
                    };
                    if matches(i + step, j + step) {
                        Some((step, step))
                    } else if matches(i, j + step) {
                        Some((0, step))
                    } else if matches(i + step, j) {
                        Some((step, 0))
                    } else {
                        None
                    }
                });
                let (gone, came) = next.unwrap_or((1, 1));
                for item in old.iter().skip(i).take(gone) {
                    region.push(item.reach);
                }
                for item in new.iter().skip(j).take(came) {
                    region.push(item.reach);
                }
                i = (i + gone).min(old.len());
                j = (j + came).min(new.len());
                if region.area() > limit {
                    return None;
                }
            }
        }
        if reordered {
            // Kept primitives must still paint in the same sequence.
            self.orders.sort_unstable();
            if self.orders.windows(2).any(|pair| pair[0][1] > pair[1][1]) {
                return None;
            }
        }
        Some(region)
    }

    /// Whether an opaque quad above the base lies in `rect`, where glass in
    /// the base can see it.
    fn covers(&self, rect: Rect) -> bool {
        self.now.base[COVERS]
            .iter()
            .any(|item| intersects(item.reach, rect))
    }

    /// The glass that samples pixels in `rect`.
    pub(crate) fn glass(&self, rect: Rect) -> impl Iterator<Item = &Glass> {
        self.glass
            .iter()
            .filter(move |glass| intersects(glass.reads, rect))
    }

    /// The parts of `range` that lie over the base.
    fn over(&self, kind: usize, range: Range<usize>) -> impl Iterator<Item = Range<usize>> {
        self.runs(
            kind,
            range,
            move |_, over| if over { Pick::Draw } else { Pick::Break },
        )
    }

    /// The parts of `range` in the base that may touch `rect`.
    fn base(
        &self,
        kind: usize,
        range: Range<usize>,
        rect: Rect,
    ) -> impl Iterator<Item = Range<usize>> {
        self.runs(kind, range, move |item, over| match over {
            true => Pick::Break,
            false if intersects(item.reach, rect) => Pick::Draw,
            false => Pick::Either,
        })
    }

    fn runs(
        &self,
        kind: usize,
        mut range: Range<usize>,
        pick: impl Fn(&Item, bool) -> Pick,
    ) -> impl Iterator<Item = Range<usize>> {
        let (items, over) = (&self.now.kinds[kind], &self.now.over[kind]);
        std::iter::from_fn(move || {
            let start = range.find(|&i| matches!(pick(&items[i], over[i]), Pick::Draw))?;
            let mut end = start + 1;
            for i in range.by_ref() {
                match pick(&items[i], over[i]) {
                    Pick::Draw => end = i + 1,
                    // A short gap costs less to draw than another call.
                    // Neighbouring glass quads stay together: they share a snapshot.
                    Pick::Either if kind == QUADS || i - end < 32 => {}
                    _ => break,
                }
            }
            Some(start..end)
        })
    }
}

enum Pick {
    Draw,
    Either,
    Break,
}

/// Which of a scene's primitives a pass draws.
#[derive(Clone, Copy)]
pub(crate) enum Portion<'a> {
    All,
    /// What the base holds inside a rectangle.
    Base(&'a History, Rect),
    /// What is painted above the base.
    Over(&'a History),
}

impl Portion<'_> {
    /// Adds the parts of a batch to draw to `runs`.
    pub(crate) fn runs(&self, kind: usize, range: Range<usize>, runs: &mut Vec<Range<usize>>) {
        match self {
            Portion::All => runs.push(range),
            Portion::Base(history, rect) => runs.extend(history.base(kind, range, *rect)),
            Portion::Over(history) => runs.extend(history.over(kind, range)),
        }
    }

    /// Adds the quads whose opaque rectangles to lay down first to `runs`.
    pub(crate) fn opaque(&self, count: usize, runs: &mut Vec<Range<usize>>) {
        // Glass can see the opaque quads above it.
        if let Portion::Base(history, rect) = self
            && history.covers(*rect)
        {
            runs.extend(history.over(QUADS, 0..count));
        }
        self.runs(QUADS, 0..count, runs);
    }
}

/// Decides, frame by frame, whether to draw through the base.
#[derive(Default)]
pub(crate) struct Retention {
    history: History,
    /// Whether the base holds the primitives in `history`.
    current: bool,
    /// Whether the last frame changed little.
    calm: bool,
    /// Whole frames in a row, and how many more to draw without comparing.
    busy: u32,
    skip: u32,
}

/// How to bring the base up to date. No rectangles: it is.
pub(crate) struct Repaint {
    pub(crate) history: History,
    pub(crate) rects: Vec<Rect>,
    /// Whether to repaint all of it, whatever it held.
    pub(crate) renew: bool,
}

impl Retention {
    /// Distrusts the base's pixels and the scene it was compared against.
    pub(crate) fn forget(&mut self) {
        self.history.forget();
        self.current = false;
        self.calm = false;
    }

    /// Returns `None` when so much changed that drawing the frame straight
    /// into its target is cheaper. Otherwise the caller repaints the base and
    /// returns the history through [`Self::repainted`].
    pub(crate) fn plan(
        &mut self,
        scene: &Scene,
        size: [u32; 2],
        versions: Versions,
        find: impl FnOnce(&Scene) -> Vec<Glass>,
    ) -> Option<Repaint> {
        if self.skip > 0 {
            self.skip -= 1;
            return None;
        }
        let change = self.history.update(scene, size, versions, find);
        let was_calm = std::mem::replace(&mut self.calm, change != Change::Whole);
        // One busy frame among calm ones still renews the base, so that input
        // slower than the display repaints once per change. In a longer run
        // the base would cost a copy that nothing uses.
        let rects = match change {
            Change::Rects(rects) if self.current => Some(rects),
            Change::Whole if !was_calm || !self.history.known() => {
                self.current = false;
                self.busy += 1;
                // The next comparison needs one frame to compare against.
                if self.busy.is_multiple_of(2) {
                    self.skip = BUSY_FRAMES;
                    self.history.forget();
                }
                return None;
            }
            _ => None,
        };
        self.busy = 0;
        self.current = false;
        Some(Repaint {
            history: std::mem::take(&mut self.history),
            renew: rects.is_none(),
            rects: rects.unwrap_or_else(|| vec![[0, 0, size[0] as i32, size[1] as i32]]),
        })
    }

    /// Takes the history back once the base was repainted, or was not.
    pub(crate) fn repainted(&mut self, history: History, done: bool) {
        self.history = history;
        self.current = done;
    }
}
