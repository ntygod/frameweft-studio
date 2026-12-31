//! Carry a primary line with one caption, still image or stroke onto the
//! plane rebuilt for the new cut. Resolve stills by content before writing.
//! The new film keeps its own corners, track, span, original lettering and
//! samples. Old masks, occlusion, plates, checks and media stay behind.
use super::*;
use crate::review::canvas::{Goal, Selection};
use crate::surface::art::{self, Content};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layout {
    /// Keep the old plane-relative centers and widths of both lines.
    #[default]
    Relative,
    /// Use the new plane's automatic arrangement of one line and a caption.
    Fit,
    /// Explicit consent for a still or stroke at its old relative position.
    Graphic,
}

/// What a plane row could carry, shown before any decision. Data only.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Offer {
    supported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    text: String,
    /// The old primary still shows the original lettering of the old film.
    kept: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    caption: Option<art::Item>,
    #[serde(skip_serializing_if = "Option::is_none")]
    graphic: Option<art::Item>,
}

/// A layout that does not hold on the new plane. The row stays unapplied
/// and the editor can finish the arrangement in the front view.
#[derive(Debug)]
pub(super) struct Unplaced {
    pub message: String,
    pub report: Value,
}
impl std::fmt::Display for Unplaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Unplaced {}
fn unplaced(message: impl Into<String>, report: Value) -> anyhow::Error {
    anyhow::Error::new(Unplaced {
        message: message.into(),
        report,
    })
}

pub(super) fn offer(c: &Clip) -> Option<Offer> {
    let a = c.plane.as_ref().filter(|a| !a.artwork.is_empty())?;
    let checked = extra(c, false);
    Some(Offer {
        supported: checked.is_ok(),
        reason: checked.as_ref().err().cloned(),
        text: c.text.clone(),
        kept: crate::template::original_word(c),
        caption: (a.artwork.len() == 1 && matches!(&a.artwork[0].content, Content::Text { .. }))
            .then(|| a.artwork[0].clone()),
        graphic: extra(c, true).ok().cloned(),
    })
}

fn extra(c: &Clip, graphic: bool) -> std::result::Result<&art::Item, String> {
    let Some(a) = c.plane.as_deref() else {
        return Err("请选择四角平面上的文字层".into());
    };
    let why = if c.kind != "patch" || c.object_kind() != "text" {
        "只沿用四角平面上的文字层"
    } else if c.hidden {
        "旧版图层已隐藏"
    } else if c.opacity <= 0. {
        "旧版图层完全透明，没有可沿用的可见图文"
    } else if a.mesh.is_some() {
        "旧版平面带曲面网格，本轮不沿用"
    } else if a.aspect.is_some() {
        "旧版平面用了自定义宽高比，本轮不沿用"
    } else if !a.decal.is_empty() {
        "旧版主层是图片，本轮不沿用"
    } else if c.text.trim().is_empty() {
        "旧版主文字为空"
    } else if c.text.contains(LINE_BREAKS) {
        "旧版主文有多行，本轮只沿用单行主文"
    } else if !c.keys.is_empty() || c.cue.is_some() {
        "旧版主层有关键帧或动画，本轮不沿用"
    } else if c.typeset.as_ref().is_some_and(|t| !t.runs.is_empty()) {
        "旧版主文有局部样式，本轮不沿用"
    } else if a.artwork.is_empty() {
        "旧版平面没有副标题，请直接迁移主文"
    } else {
        ""
    };
    if !why.is_empty() {
        return Err(why.into());
    }
    let [item] = a.artwork.as_slice() else {
        return Err(format!(
            "旧版平面有 {} 个附加图层，请先选定一个副标题、静态图片或笔画",
            a.artwork.len()
        ));
    };
    if graphic {
        if !matches!(item.content, Content::Image { .. } | Content::Stroke { .. }) {
            return Err("沿用平面图案只接受一张静态图片或一条手绘笔画".into());
        }
        return item
            .visible()
            .then_some(item)
            .ok_or_else(|| "旧版图案不可见".into());
    }
    let Content::Text { text, .. } = &item.content else {
        return Err(if matches!(&item.content, Content::Video(_)) {
            "视频含独立时间映射，请在新片中重新设置"
        } else {
            "静态图片和手绘笔画请明确选择「沿用平面图案」"
        }
        .into());
    };
    if text.trim().is_empty() {
        return Err("旧版副标题为空".into());
    }
    if text.contains(LINE_BREAKS) {
        return Err("旧版副标题有多行，本轮只沿用一行副标题".into());
    }
    if !item.visible() {
        return Err("旧版副标题已隐藏或完全透明".into());
    }
    Ok(item)
}

const LINE_BREAKS: [char; 4] = ['\n', '\r', '\u{2028}', '\u{2029}'];

// Point only at choices this row still offers: the automatic layout is
// hidden for a kept original word and was already tried with `fit`.
fn retry_hint(kept: bool, layout: Layout) -> &'static str {
    if kept || layout != Layout::Relative {
        "可在正视编辑中调整"
    } else {
        "可改选「按新平面自动排版」，或在正视编辑中调整"
    }
}

// The new plane's own observation, independently of the design written on it.
fn own(c: &Clip) -> Result<Value> {
    let mut a = c.plane.as_deref().context("新片平面丢失")?.clone();
    a.artwork.clear();
    Ok(json!([
        serde_json::to_value(&a)?,
        [c.start, c.len, c.offset, c.track],
        [&c.parent, &c.asset, &c.original, c.hidden]
    ]))
}

pub(super) struct Carried {
    pub id: String,
    pub proof: Value,
    pub report: Value,
    pub assets: BTreeMap<String, String>,
}

/// Write the design to the chosen rebuilt plane on a private copy, then
/// verify the plane, the layout and the composite against this new cut.
#[allow(clippy::too_many_arguments)]
pub(super) fn install(
    old: &Project,
    p: &mut Project,
    root: &str,
    old_root: &str,
    row: &Item,
    answer: &Decision,
    link_images: bool,
    shot: Option<&str>,
    used: &BTreeSet<String>,
    media: &mut Media,
    draw: &mut crate::render::Renderer,
    stop: &AtomicBool,
) -> Result<Carried> {
    let src = old.clip(&row.id)?;
    let layout = answer.layout.unwrap_or_default();
    let graphic = layout == Layout::Graphic;
    let original_item = extra(src, graphic).map_err(anyhow::Error::msg)?;
    let role = if graphic { "graphic" } else { "caption" };
    ensure!(
        answer.text.is_none() && answer.original.is_none(),
        "沿用旧版图文时不改写文字，采纳后可在正视编辑中修改"
    );
    // The candidates of a deleted shot are look-alikes, not correspondences.
    ensure!(
        shot != Some("deleted") && !row.options.is_empty(),
        "旧镜头在新片中已删除，没有对应的新平面，保留现值"
    );
    ensure!(
        shot == Some("matched") || answer.candidate.is_some(),
        "有相似镜头，请先在「新镜头」中选择对应的一处"
    );
    let option = row
        .options
        .get(answer.candidate.unwrap_or(0))
        .context("请选择对应的新镜头")?;
    // A look-alike shot without matched timing is not a correspondence.
    ensure!(
        option.time_status == "aligned",
        "所选新镜头与旧镜头的时序不确定，保留现值"
    );
    let shot = option.new_range.context("请选择对应的新镜头")?;
    let target = active_target(p, root, row, answer)?.clone();
    let range = row.range.context("请指定对应图层的时间范围")?;
    ensure!(
        contains(shot, range),
        "所选时段超出对应的新镜头，请重新选择"
    );
    ensure!(!used.contains(&target.id), "这个新位置已配给另一项");
    ensure!(!p.protected(&target), "新片图层受保护，保留现值");
    ensure!(!target.hidden, "新片图层已隐藏，保留现值");
    ensure!(
        target.opacity > 0.,
        "新片主文完全透明，写入后看不到，保留现值"
    );
    let plane = target
        .plane
        .as_deref()
        .context("请选择新片中已重建的四角平面文字")?;
    ensure!(
        plane.mesh.is_none() && plane.aspect.is_none() && plane.decal.is_empty(),
        "新片平面带曲面网格、自定义宽高比或贴图，保留现值"
    );
    // Neither refusal below offers a prefilled draft: point outside the dialog.
    ensure!(
        plane.artwork.is_empty() && target.text == target.original,
        "新片平面已有设计，保留现值。如需替换，请回到编辑器，在正视编辑中手动修改"
    );
    ensure!(
        target.keys.is_empty() && target.cue.is_none(),
        "新片平面有关键帧或动画，保留现值"
    );
    // The fitted original keeps its recorded style key, whatever x, y and
    // scale the fit produced; correcting the track does not change it. A
    // moved, scaled, rotated, recoloured or faded primary does.
    ensure!(
        crate::template::original_word(&target),
        "新片主文的位置、缩放、旋转、颜色、透明度或字体已改过，保留现值。如需替换，请回到编辑器，在正视编辑中手动修改"
    );
    let t = row
        .at
        .filter(|&f| target.applies(f))
        .unwrap_or_else(|| anchor(&target));
    ensure!(
        target.applies(t),
        "新片平面在参考帧没有跟踪结果，请先校准四角"
    );
    let from_t = if src.applies(row.old_at) {
        row.old_at
    } else {
        anchor(src)
    };
    let before = art::board(&mut crate::surface::Cache::default(), old, src, from_t)?;
    let old_lead = before.primary.context("旧版主文没有可测量的笔画")?;
    let old_line = before
        .items
        .iter()
        .find(|(i, _)| *i == 0)
        .map(|&(_, b)| b)
        .context("旧版附加图层没有可测量的内容")?;
    let mut report = json!({
        "layout": layout, "frame": t, "sourceFrame": from_t,
        "source": {"id": src.id, "range": span(src), "text": src.text, "kept": before.kept,
                   (role): original_item, "reference": before.dims,
                   "clearance": old_lead.clearance(&old_line)},
        "target": {"id": target.id, "range": span(&target), "original": target.original},
        "notCopied": ["track", "mask", "occlusion", "plate", "proof", "media"],
    });

    // A kept original word is the new film's own lettering at its own place.
    let mut values = serde_json::Map::new();
    if !before.kept {
        values.insert("text".into(), json!(src.text));
    }
    let mut scratch = p.clone();
    let mut assets = BTreeMap::new();
    let mut item = original_item.clone();
    if let Content::Image { asset } = &mut item.content {
        let source = old.asset(asset)?;
        *asset = transfer::link_image(&mut scratch, source, link_images, || running(stop))?;
        assets.insert(asset.clone(), source.digest.clone());
        report["image"] = json!({"id":asset,"linked":scratch.assets.len()>p.assets.len()});
    }
    let mut seed = json!({"op":"surfaceArt","id":target.id,"t":t,"artwork":[item]});
    if !values.is_empty() {
        seed["values"] = Value::Object(values.clone());
    }
    let mut probe = target.clone();
    art::Change::parse(&scratch, &target, &seed)?.apply(&mut probe);
    let mut cache = crate::surface::Cache::default();
    match layout {
        Layout::Relative | Layout::Graphic if before.kept => {}
        Layout::Relative | Layout::Graphic => {
            let held = art::hold(&mut cache, &scratch, &probe, t, &old_lead, before.dims)?;
            let Some([x, y, scale, angle]) = held else {
                return Err(unplaced(
                    format!(
                        "新平面无法保持旧版主文的相对位置和大小，未写入。{}",
                        retry_hint(before.kept, layout)
                    ),
                    report,
                ));
            };
            for (k, v) in [("x", x), ("y", y), ("scale", scale), ("angle", angle)] {
                values.insert(k.into(), json!(v));
            }
        }
        // The fit moves and rescales the primary. A kept original word would
        // be redrawn instead of sampled from this film.
        Layout::Fit if before.kept => {
            return Err(unplaced(
                "旧版主文仍是原片印字，自动排版会移动并重绘新片原字，未写入。请按旧版相对位置沿用，或在正视编辑中调整",
                report,
            ));
        }
        Layout::Fit => {
            let Some(fit) = art::board(&mut cache, p, &probe, t)?.fit else {
                return Err(unplaced(
                    "新平面无法自动排版，未写入。请在正视编辑中调整",
                    report,
                ));
            };
            let [moved]: [art::Item; 1] = serde_json::from_value(fit["artwork"].clone())?;
            ensure!(
                moved.key == item.key && moved.content == item.content,
                "自动排版改变了副标题内容，已停止"
            );
            item = moved;
            for k in ["x", "y", "scale", "angle"] {
                values.insert(k.into(), fit["values"][k].clone());
            }
        }
    }
    let mut op = json!({"op":"surfaceArt","id":target.id,"t":t,"artwork":[item]});
    if !values.is_empty() {
        op["values"] = Value::Object(values);
    }
    report["write"] = op.clone();
    running(stop)?;
    crate::api::execute(&mut scratch, &[op], media, |_, _| running(stop))?;
    p.allow_automation(&scratch)?;
    let after = scratch.clip(&target.id)?.clone();
    ensure!(
        own(&after)? == own(&target)?,
        "写入改动了新片的平面、跟踪或时段，已停止"
    );

    // Clipping alone misses two lines that collide inside the plane.
    let result = art::board(&mut cache, &scratch, &after, t)?;
    let lead = result.primary.context("新版主文没有可测量的笔画")?;
    let line = result
        .items
        .iter()
        .find(|(i, _)| *i == 0)
        .map(|&(_, b)| b)
        .context("新版附加图层没有可测量的内容")?;
    let gap = lead.clearance(&line);
    report["reference"] = json!(result.dims);
    report["clipped"] = json!(result.clipped);
    report["clearance"] = json!(gap);
    report["inkPx"] = json!({"primary": lead.ink_size()[1], (role): line.ink_size()[1]});
    report["boxes"] = json!({"primary": lead, (role): line});
    let hint = retry_hint(before.kept, layout);
    if !result.clipped.is_empty() {
        return Err(unplaced(
            format!("在新平面上有图文超出边缘，未写入。{hint}"),
            report,
        ));
    }
    if gap < -0.5 {
        let note = if old_lead.clearance(&old_line) < -0.5 {
            "，旧版两层本身已重叠"
        } else {
            ""
        };
        return Err(unplaced(
            format!(
                "在新平面上主文与{}重叠约 {:.1} 参考像素{note}，未写入。{hint}",
                if graphic { "图案" } else { "副标题" },
                -gap
            ),
            report,
        ));
    }

    // Read the new cut again. The old verdicts and samples are not reused.
    let old_rect = row.old_rect.context("缺少旧版招牌位置")?;
    let rect = after.region(t);
    let verdict =
        crate::migration::compare_region(old, old_root, row.old_at, old_rect, p, root, t, rect)?;
    ensure!(
        verdict["status"] != "different",
        "新旧招牌的原片轮廓不一致，请确认选中的是同一块招牌"
    );
    let goal = Selection {
        source_id: root.into(),
        frame: t,
        rect: Some(rect),
        evidence: "recut".into(),
        goal: Goal::Text {
            range: span(&after),
            original: after.original.clone(),
            text: after.text.clone(),
        },
    };
    running(stop)?;
    let mut proof = goal.inspect(p, &scratch, &after.id, draw, stop)?;
    ensure!(
        proof["status"] != "blocked",
        "目标之外的相邻画面有变化，请缩小修改范围"
    );
    // A write that no sampled frame of the span shows is not an adoption.
    let seen = proof["samples"].as_array().is_some_and(|samples| {
        samples
            .iter()
            .any(|s| s["expect"] == "changed" && s["pixels"].as_u64().is_some_and(|n| n > 0))
    });
    ensure!(
        seen,
        "写入后新片画面没有可见变化，未写入。请检查新片平面是否可见或被前景完全挡住"
    );
    if graphic {
        // A changed main line alone must not count as a visible new image.
        let mut without = scratch.frame_view(t);
        let layer = without
            .clips
            .iter_mut()
            .find(|c| c.id == after.id)
            .context("当前帧没有该平面")?;
        Arc::make_mut(layer.plane.as_mut().unwrap()).artwork.clear();
        let bare = draw.frame(&without, t, false)?;
        let full = draw.frame(&scratch, t, false)?;
        let pixels = bare
            .pixels()
            .zip(full.pixels())
            .filter(|(a, b)| a != b)
            .count();
        ensure!(pixels > 0, "图案在参考帧不可见，请查看遮挡或改选另一帧");
        report["graphicPixels"] = json!(pixels);
    }
    let mut review = verdict["status"] != "matched";
    for (name, height) in [("主文", lead.ink_size()[1]), ("副标题", line.ink_size()[1])] {
        if height < 8. && (!graphic || name == "主文") {
            review = true;
            proof["risks"]
                .as_array_mut()
                .context("缺少风险列表")?
                .push(json!({
                    "code":"small_text","frame":t,
                    "label":format!("{name}在参考帧约 {height:.1} 像素高，请按实际观看尺寸核对")
                }));
        }
    }
    if review && proof["status"] == "ready" {
        proof["status"] = "review".into();
    }
    proof["region"] = verdict;
    scratch.check()?;
    *p = scratch;
    Ok(Carried {
        id: after.id,
        proof,
        report,
        assets,
    })
}
