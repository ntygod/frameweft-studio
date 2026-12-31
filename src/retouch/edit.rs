use super::*;
pub const ARGS: &str = "id t action mark mode nodes points start end follow donor donorFrame donorLayer live feather diameter opacity hardness invert hidden guard node part to reach smooth snap split tolerance isolate";
#[derive(Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub(super) enum Action {
    Create,
    Trace,
    Move,
    Snap,
    Smooth,
    Corner,
    Insert,
    Delete,
    DropKey,
    Set,
    Shift,
    Track,
    Remove,
    Extract,
    Raise,
    Lower,
    Copy,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Cmd {
    pub action: Action,
    pub mark: Option<String>,
    pub t: i64,
    mode: Option<Mode>,
    nodes: Option<Vec<Knot>>,
    points: Option<Vec<V>>,
    start: Option<i64>,
    end: Option<i64>,
    follow: Option<Follow>,
    donor: Option<V>,
    donor_frame: Option<i64>,
    donor_layer: Option<String>,
    live: Option<bool>,
    feather: Option<f32>,
    diameter: Option<f32>,
    opacity: Option<f32>,
    hardness: Option<f32>,
    invert: Option<bool>,
    isolate: Option<bool>,
    hidden: Option<bool>,
    guard: Option<String>,
    node: Option<usize>,
    part: Option<usize>,
    to: Option<V>,
    reach: Option<i64>,
    smooth: Option<bool>,
    snap: Option<f32>,
    split: Option<f32>,
    tolerance: Option<f32>,
}
impl Cmd {
    fn props(&self, p: &Project, c: &Clip, m: &mut Mark) -> Result<()> {
        if let Some(mode) = self.mode {
            ensure!(
                mode.paint() == m.mode.paint() && (mode != Mode::Reshape || !m.original.is_empty()),
                "当前笔画不支持此混合方式"
            );
            m.mode = mode;
        }
        macro_rules! set{($($v:ident),*)=>{$(if let Some(x)=self.$v{m.$v=x})*}}
        set!(feather, diameter, opacity, hardness, invert, hidden);
        if let Some(id) = self.guard.as_ref() {
            m.guard = if id.is_empty() {
                String::new()
            } else {
                let layer = p.clip(id)?;
                ensure!(
                    layer.kind == "cutout"
                        && layer.asset == source(p, c)?.asset
                        && layer.id != c.id,
                    "请选择同源的另一主体作为前景"
                );
                layer.matte_id().into()
            }
        }
        if self.start.is_some() || self.end.is_some() {
            let [l, r] = m.span(c);
            let (a, b) = (self.start.unwrap_or(l), self.end.unwrap_or(r));
            ensure!(
                c.start <= a && a < b && b <= c.end(),
                "请在当前片段内指定时间范围"
            );
            (m.lo, m.hi) = c.source_window(a, b);
        }
        if m.mode.paint() {
            let pt = self
                .donor
                .or_else(|| m.donor.as_ref().map(|d| d.point))
                .context("按住 Alt 点击原片取样，或先选取样帧")?;
            let mut s = m.donor.take().unwrap_or(Sample {
                point: pt,
                frame: None,
                asset: String::new(),
            });
            s.point = pt;
            if self.live == Some(true) {
                s.asset.clear();
                s.frame = None
            } else if self.donor_frame.is_some() || self.donor_layer.is_some() {
                let other = self
                    .donor_layer
                    .as_deref()
                    .filter(|v| !v.is_empty())
                    .map(|id| p.clip(id))
                    .transpose()?
                    .unwrap_or(source(p, c)?);
                let f = self.donor_frame.unwrap_or(self.t);
                ensure!(other.visual() && other.active(f), "取样帧不在来源图层内");
                s.frame = Some(other.local(f));
                s.asset = if source(p, c)?.asset == other.asset {
                    String::new()
                } else {
                    other.asset.clone()
                }
            }
            if self.donor.is_some()
                && s.frame.is_none()
                && m.follow != Follow::Fixed
                && self.t != c.timeline(m.base)
            {
                // A live sample is picked on the displayed frame. Persist its
                // material position in the author's original reference chart.
                let at = m.warp(c, self.t).context("本帧定位缺失，无法取样")?;
                let base = m
                    .warp(c, c.timeline(m.base))
                    .context("参考帧已移出范围，改用锁帧取样")?;
                s.point = base.at(at.unwarp(pt));
            }
            m.donor = Some(s);
        }
        Ok(())
    }
}
fn key(m: &mut Mark, c: &Clip, t: i64, index: usize, goal: Knot, reach: i64) -> Result<()> {
    let f = c.local(t);
    let current = if reach < 0 {
        m.at(time(c, t))[index]
    } else {
        m.nodes[index]
    };
    let before = m.nodes[index];
    if reach < 0 {
        // Translate the entire basis, leaving other explicitly keyed positions fixed.
        let change: Knot = std::array::from_fn(|j| sub(goal[j], current[j]));
        if m.mode.paint() {
            for n in &mut m.nodes {
                for j in 0..3 {
                    n[j] = add(n[j], change[j])
                }
            }
        } else {
            m.nodes[index] = std::array::from_fn(|j| add(before[j], change[j]));
        }
        for k in &mut m.keys {
            if k.node == index && k.f != f {
                k.delta = std::array::from_fn(|j| sub(k.delta[j], change[j]))
            }
        }
        return Ok(());
    }
    ensure!(reach <= 1000000, "影响区间太长");
    m.keys.retain(|k| k.node != index || k.f != f);
    let delta = std::array::from_fn(|j| sub(goal[j], before[j]));
    m.keys.push(Key {
        node: index,
        f,
        delta,
        reach,
    });
    // On interpolated samples, solve for the control at the nearest source
    // instant, keeping the adjacent manual controls exactly fixed.
    if c.blend_at(t).is_some() {
        let target = m.at(time(c, t))[index];
        let at = m.keys.len() - 1;
        m.keys[at].delta[0][0] += 1.;
        let gain = m.at(time(c, t))[index][0][0] - target[0][0];
        ensure!(gain.abs() > 0.04, "请定位到相邻源帧后调整");
        m.keys[at].delta =
            std::array::from_fn(|j| add(delta[j], mul(sub(goal[j], target[j]), 1. / gain)))
    }
    Ok(())
}
fn insert(m: &mut Mark, i: usize, u: f32) {
    let n = m.nodes.len();
    let j = (i + 1) % n;
    fn refine(k: &mut Vec<Knot>, i: usize, j: usize, u: f32) {
        let (x, p, y) = split(seg(k, i), u);
        k[i][2] = x;
        k[j][1] = y;
        k.insert(i + 1, p)
    }
    let mut keyed = BTreeMap::<i64, i64>::new();
    for k in &m.keys {
        if k.node == i || k.node == j {
            keyed.insert(k.f, k.reach);
        }
    }
    let new = keyed
        .into_iter()
        .map(|(f, reach)| {
            let mut body = m.at(f as f64);
            refine(&mut body, i, j, u);
            (f, reach, body[i + 1])
        })
        .collect::<Vec<_>>();
    refine(&mut m.nodes, i, j, u);
    if !m.original.is_empty() {
        refine(&mut m.original, i, j, u)
    }
    for k in &mut m.keys {
        if k.node == i {
            k.delta[2] = mix(k.delta[0], k.delta[2], u)
        }
        if k.node == j {
            k.delta[1] = mix(k.delta[1], k.delta[0], u)
        }
        if k.node > i {
            k.node += 1
        }
    }
    for (f, reach, p) in new {
        m.keys.push(Key {
            node: i + 1,
            f,
            reach,
            delta: std::array::from_fn(|j| sub(p[j], m.nodes[i + 1][j])),
        })
    }
}
pub(super) fn change(
    p: &Project,
    c: &Clip,
    cmd: Cmd,
    media: &mut Media,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<(Stack, String)> {
    use Action::*;
    let mut stack = c.touch.as_deref().cloned().unwrap_or_default();
    if let Some(a) = cmd.isolate {
        ensure!(
            matches!(c.kind.as_str(), "video" | "image"),
            "只有原片可切换图层透明度"
        );
        stack.isolate = Some(a)
    }
    let src = source(p, c)?;
    let t = cmd.t;
    ensure!(c.active(t), "当前帧不在图层内");
    let f = c.local(t);
    if matches!(cmd.action, Create | Trace) {
        let mode = if cmd.action == Trace {
            Mode::Reshape
        } else {
            cmd.mode.unwrap_or(Mode::Add)
        };
        let size = dims(p, c)?;
        let follow = cmd
            .follow
            .unwrap_or(if c.kind == "cutout" || c.plane.is_some() {
                Follow::Layer
            } else {
                Follow::Fixed
            });
        let mut body = if cmd.action == Trace {
            track::trace(
                c,
                t,
                media.pixels_for_tools(p, src, t)?.as_ref(),
                cmd.to,
                cmd.tolerance.unwrap_or(2.4),
            )?
        } else if let Some(k) = &cmd.nodes {
            k.clone()
        } else {
            let mut body = cmd
                .points
                .as_ref()
                .context("缺少路径点")?
                .iter()
                .map(|&p| [p; 3])
                .collect::<Vec<_>>();
            if cmd.smooth == Some(true) && !mode.paint() {
                for i in 0..body.len() {
                    track::smooth(&mut body, i)
                }
            }
            body
        };
        ensure!(
            (if mode.paint() { 1..=8192 } else { 3..=1024 }).contains(&body.len())
                && body
                    .iter()
                    .flatten()
                    .flatten()
                    .all(|v| (-2.0..=3.).contains(v)),
            "请围出完整选区"
        );
        if let Some(radius) = cmd.snap.filter(|v| *v > 0.)
            && cmd.action == Create
            && !mode.paint()
        {
            let old = body.clone();
            let img = media.pixels_for_tools(p, src, t)?;
            for (i, k) in body.iter_mut().enumerate() {
                let d = track::snap(&old, i, &img, radius);
                *k = k.map(|v| add(v, d))
            }
        }
        let (lo, hi) = c.bounds();
        let mut m = Mark {
            id: cmd
                .mark
                .clone()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(uid),
            mode,
            hidden: false,
            follow: Follow::Fixed,
            base: f,
            lo,
            hi,
            feather: 1.,
            diameter: 22.,
            hardness: 0.7,
            opacity: 1.,
            invert: false,
            size,
            nodes: body,
            keys: vec![],
            original: vec![],
            guard: String::new(),
            donor: None,
            motion: None,
        };
        if cmd.action == Trace {
            m.original = m.nodes.clone()
        }
        cmd.props(p, c, &mut m)?;
        if follow == Follow::Flow {
            track::solve(p, c, &mut m, t, None, progress)?
        } else if follow != Follow::Fixed {
            track::rebind(c, &mut m, t, follow, None)?
        }
        let id = m.id.clone();
        stack.marks.push(Arc::new(m));
        stack.check_against(p, c.touch.as_deref())?;
        return Ok((stack, id));
    }
    let id = cmd.mark.as_deref().context("请选择路径或笔画")?;
    let index = stack
        .marks
        .iter()
        .position(|m| m.id == id)
        .context("找不到精修笔画")?;
    match cmd.action {
        Remove => {
            stack.marks.remove(index);
            return Ok((stack, String::new()));
        }
        Raise | Lower => {
            let end = if cmd.action == Raise {
                (index + 1).min(stack.marks.len() - 1)
            } else {
                index.saturating_sub(1)
            };
            stack.marks.swap(index, end);
            return Ok((stack, id.into()));
        }
        Copy => {
            let mut m = (*stack.marks[index]).clone();
            m.id = uid();
            let id = m.id.clone();
            stack.marks.push(Arc::new(m));
            return Ok((stack, id));
        }
        _ => {}
    }
    let m = Arc::make_mut(&mut stack.marks[index]);
    if matches!(cmd.action, Set | Track) {
        cmd.props(p, c, m)?;
        if cmd.action == Track || cmd.follow == Some(Follow::Flow) {
            track::solve(p, c, m, t, cmd.to, progress)?
        } else if let Some(follow) = cmd.follow
            && follow != m.follow
        {
            track::rebind(c, m, t, follow, None)?
        }
    } else {
        let i = cmd.node.unwrap_or(0);
        ensure!(
            i < m.nodes.len()
                && (!m.mode.paint() || matches!(cmd.action, Shift | Move | DropKey) && i == 0),
            "请选择有效的路径点"
        );
        match cmd.action {
            Insert => insert(m, i, cmd.split.unwrap_or(0.5).clamp(0.01, 0.99)),
            Delete => {
                ensure!(m.nodes.len() > 3, "闭合路径至少保留三个点");
                m.nodes.remove(i);
                if !m.original.is_empty() {
                    m.original.remove(i);
                }
                m.keys.retain(|k| k.node != i);
                for k in &mut m.keys {
                    if k.node > i {
                        k.node -= 1
                    }
                }
            }
            DropKey => m
                .keys
                .retain(|k| k.f != f || cmd.node.is_some() && k.node != i),
            Move | Shift | Smooth | Corner | Snap => {
                let warp = m
                    .warp(c, t)
                    .context("本帧定位缺失，请先补充跟踪参考或切换为固定")?;
                let mut view = m.display(c, t, &warp);
                let part = cmd.part.unwrap_or(0);
                ensure!(part < 3, "控制柄无效");
                let mut all = false;
                if matches!(cmd.action, Move | Shift) {
                    let dest = cmd.to.context("缺少拖动位置")?;
                    ensure!(
                        dest.iter().all(|x| (-1.0..=2.).contains(x)),
                        "目标离画面太远"
                    );
                    let d = sub(dest, view[i][part]);
                    if cmd.action == Shift {
                        all = true;
                        for k in &mut view {
                            *k = k.map(|p| add(p, d))
                        }
                    } else if part == 0 {
                        view[i] = view[i].map(|p| add(p, d))
                    } else {
                        let [pt, _, _] = view[i];
                        let b = 3 - part;
                        view[i][part] = dest;
                        if cmd.smooth.unwrap_or(true) {
                            let size = m.size;
                            let len = length(scale(sub(view[i][b], pt), size));
                            let rm = scale(sub(dest, pt), size);
                            view[i][b] = sub(
                                pt,
                                scale(
                                    mul(norm(rm), if len > 0.5 { len } else { length(rm) }),
                                    inv(size),
                                ),
                            );
                        }
                    }
                }
                if cmd.action == Corner {
                    view[i] = [view[i][0]; 3]
                }
                if cmd.action == Smooth {
                    track::smooth(&mut view, i)
                }
                if cmd.action == Snap || part == 0 && cmd.snap.unwrap_or_default() > 0. {
                    let im = media.pixels_for_tools(p, src, t)?;
                    all |= cmd.node.is_none();
                    let original = view.clone();
                    for j in 0..view.len() {
                        if all || j == i {
                            let d = track::snap(&original, j, &im, cmd.snap.unwrap_or(6.));
                            view[j] = view[j].map(|v| add(v, d));
                        }
                    }
                }
                for j in 0..view.len() {
                    if j == i || all && !m.mode.paint() {
                        key(
                            m,
                            c,
                            t,
                            j,
                            view[j].map(|v| warp.local_point(j, v)),
                            cmd.reach.unwrap_or(8),
                        )?
                    }
                }
            }
            _ => bail!("不支持的路径操作"),
        }
    }
    stack.check_against(p, c.touch.as_deref())?;
    Ok((stack, id.into()))
}
pub(super) fn extract(p: &mut Project, id: &str, t: i64, s: &Stack) -> Result<String> {
    let c = p.clip(id)?;
    ensure!(
        matches!(c.kind.as_str(), "video" | "image"),
        "请在原片上生成主体层"
    );
    let mut alpha = s.clone();
    alpha.empty = true;
    alpha.marks.retain(|m| !m.mode.paint());
    ensure!(
        alpha
            .marks
            .iter()
            .any(|m| m.visible(c, t).is_some() && matches!(m.mode, Mode::Add | Mode::Replace)),
        "需要一条可见的添加或替换路径"
    );
    let mut tmp = c.clone();
    tmp.kind = "cutout".into();
    tmp.touch = Some(Arc::new(alpha));
    let r = raster::expand(&tmp, t, [0., 0., 1., 1.]);
    let dst = crate::vision::extract(
        p,
        &json!({"op":"cutout","id":id,"t":t,"rect":r,"mask":"rect"}),
    )?;
    // The parent remains a full clean plate. Retain the paths as editable
    // selections for any existing repair strokes, not an extra alpha cut.
    if let Some(s) = p
        .clips
        .iter_mut()
        .find(|q| q.id == id)
        .and_then(|c| c.touch.as_mut())
    {
        if s.clips() {
            Arc::make_mut(s).isolate = Some(false)
        }
    }
    let new = p.clips.iter_mut().find(|c| c.id == dst).unwrap();
    new.touch = tmp.touch;
    Ok(dst)
}
pub(super) fn publish(
    p: &mut Project,
    id: &str,
    t: i64,
    stack: Arc<Stack>,
    as_layer: bool,
    progress: impl FnMut(f64) -> Result<()>,
) -> Result<Effect> {
    let c = p.clip(id)?;
    stack.check(p, c)?;
    if as_layer {
        let new = extract(p, id, t, &stack)?;
        return Ok(Effect::created(p, "retouch", new));
    }
    let mut effect = Effect::created(p, "retouch", id.into());
    effect.before.push(Address::of(p, c));
    effect.fields.push("touch".into());
    let old = c.touch.clone().unwrap_or_default();
    let (mut lo, mut hi) = changes(&old, &stack).unwrap_or_else(|| c.bounds());
    let refresh = c.kind == "cutout" && c.lift.is_some() && {
        let paths = |s: &Stack| {
            s.marks
                .iter()
                .filter(|m| !m.mode.paint())
                .cloned()
                .collect::<Vec<_>>()
        };
        let (a, b) = (paths(&old), paths(&stack));
        a.len() != b.len() || a.iter().zip(b).any(|(x, y)| !Arc::ptr_eq(x, &y))
    };
    p.clips.iter_mut().find(|q| q.id == id).unwrap().touch =
        (!stack.marks.is_empty() || stack.empty).then_some(stack);
    if refresh {
        let (_, span) = crate::lift::refresh(p, id, [lo, hi], progress)?;
        [lo, hi] = span;
        effect.fields.push("lift".into());
    }
    let [l, h] = crate::rotoscope::presented(p.clip(id)?, [lo, hi]);
    effect.affected = Some(Span(l, h));
    Ok(effect)
}
fn changes(a: &Stack, b: &Stack) -> Option<(i64, i64)> {
    let mut l = i64::MAX;
    let mut h = i64::MIN;
    let mut include = |lo, hi| {
        l = l.min(lo);
        h = h.max(hi)
    };
    if a.isolate != b.isolate || a.clips() != b.clips() {
        for m in a.marks.iter().chain(&b.marks).filter(|m| !m.mode.paint()) {
            include(m.lo, m.hi);
        }
    }
    for (s, other) in [(a, b), (b, a)] {
        for (i, m) in s.marks.iter().enumerate() {
            let Some(q) = other.marks.get(i).filter(|v| v.id == m.id) else {
                include(m.lo, m.hi);
                continue;
            };
            if Arc::ptr_eq(m, q) {
                continue;
            }
            let same_track = crate::dependency::shared(&m.motion, &q.motion)
                || match (&m.motion, &q.motion) {
                    (Some(x), Some(y)) => {
                        x.frames == y.frames
                            && x.mesh.as_ref().map(|a| &a.frames)
                                == y.mesh.as_ref().map(|a| &a.frames)
                    }
                    _ => false,
                };
            if same_track
                && m.nodes == q.nodes
                && m.original == q.original
                && m.hidden == q.hidden
                && m.follow == q.follow
                && m.mode == q.mode
                && m.lo == q.lo
                && m.hi == q.hi
                && m.feather == q.feather
                && m.diameter == q.diameter
                && m.hardness == q.hardness
                && m.opacity == q.opacity
                && m.invert == q.invert
                && m.donor == q.donor
                && m.guard == q.guard
            {
                for k in &m.keys {
                    if !q.keys.contains(k) {
                        // Neighbouring keys constrain the interpolation on either side.
                        let mut lo = k.f - k.reach;
                        let mut hi = k.f + k.reach + 1;
                        if k.reach > 0 {
                            // Inserting a control also changes the ease-out
                            // of its nearest neighbour, never earlier spans.
                            let mut left = None::<i64>;
                            let mut right = None::<i64>;
                            for v in &m.keys {
                                if v.node == k.node && v.reach > 0 {
                                    if v.f < k.f {
                                        left = Some(left.unwrap_or(i64::MIN).max(v.f))
                                    }
                                    if v.f > k.f {
                                        right = Some(right.unwrap_or(i64::MAX).min(v.f))
                                    }
                                }
                            }
                            if let Some(f) = left {
                                lo = f + 1
                            }
                            if let Some(f) = right {
                                hi = f
                            }
                        }
                        include(m.lo.max(lo), m.hi.min(hi))
                    }
                }
            } else {
                include(m.lo, m.hi)
            }
        }
    }
    (l < h).then_some((l, h))
}
pub fn windows(a: &Clip, b: &Clip) -> Option<Vec<[i64; 2]>> {
    let (l, h) = changes(
        &a.touch.clone().unwrap_or_default(),
        &b.touch.clone().unwrap_or_default(),
    )?;
    Some(vec![crate::rotoscope::presented(b, [l, h])])
}
pub fn execute(
    p: &mut Project,
    v: &Value,
    mut progress: impl FnMut(f64) -> Result<()>,
) -> Result<Effect> {
    let id = text(v, "id")?;
    let c = p.clip(&id)?;
    let cmd: Cmd = serde_json::from_value(v.clone())?;
    let t = cmd.t;
    let extract = cmd.action == Action::Extract;
    let s = if extract {
        c.touch.clone().context("请先画出路径")?
    } else {
        let (s, _) = change(p, c, cmd, &mut Media::default(), |f| progress(f * 0.8))?;
        Arc::new(s)
    };
    publish(p, &id, t, s, extract, |v| progress(0.8 + 0.2 * v))
}
