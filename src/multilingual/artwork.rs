//! Carry a localised graphic only when every recipient of the template
//! cell belongs to the confirmed mapping. A filename is not an identity.
use super::*;

pub(crate) fn link_image(
    p: &mut Project,
    source: &Asset,
    allow_link: bool,
    mut check: impl FnMut() -> Result<()>,
) -> Result<String> {
    ensure!(
        source.kind == "image" && !source.preview && !source.digest.is_empty(),
        "需要有内容指纹的原始静态图片"
    );
    if let Some(a) = p
        .assets
        .iter()
        .find(|a| a.kind == "image" && !a.preview && a.digest == source.digest && a.online())
    {
        ensure!(
            crate::memo::file(&a.path, &mut check)? == a.digest,
            "新版替换图内容已变化，请重新导入"
        );
        artwork(p, &a.id)?;
        return Ok(a.id.clone());
    }
    ensure!(
        allow_link,
        "请在新工程导入「{}」或允许引用旧版图片后重试",
        source.name
    );
    ensure!(
        source.online() && crate::memo::file(&source.path, &mut check)? == source.digest,
        "旧版的「{}」缺失或已变化，请先核对原图",
        source.name
    );

    // A repeat command must derive the same approval token. Do not let a
    // new asset accidentally resolve an unrelated, previously missing cell.
    let mut a = source.clone();
    a.id = format!("art_{:.24}", source.digest);
    let reserved = |s: &str| p.variants.iter().any(|v| v.values().any(|x| x == s));
    while reserved(&a.id) || p.assets.iter().any(|x| x.id == a.id || x.name == a.id) {
        a.id.push('_');
    }
    if reserved(&a.name) || p.assets.iter().any(|x| x.id == a.name) {
        a.name.clone_from(&a.id);
    }
    let id = a.id.clone();
    p.assets.push(a);
    Ok(id)
}

fn picture<'a>(p: &'a Project, c: &Clip, lang: &str) -> Result<Option<&'a Asset>> {
    let v = value(p, c, lang).context("旧版未为同一字段的所有位置指定图形")?;
    if v.is_empty() {
        return Ok(None);
    }
    let a = artwork(p, v)?;
    ensure!(
        a.kind == "image" && !a.preview && !a.digest.is_empty(),
        "请单独核对非静态图片的版本"
    );
    Ok(Some(a))
}

fn mark(c: &Clip) -> bool {
    c.slot
        .as_ref()
        .is_some_and(|s| s.role == "mark" && !s.suppressed)
}

pub(super) fn carry(
    p: &mut Project,
    old: &Project,
    source: &Clip,
    id: &str,
    lang: &str,
    slots: &Slots,
    donors: &HashMap<&str, &Clip>,
    allow_link: bool,
    mut check: impl FnMut() -> Result<()>,
) -> Result<Entry> {
    let event = |status, detail: &str| Entry::new(lang, "graphic", status, detail);
    let target = p.clip(id)?;
    ensure!(mark(source) && mark(target), "请确认对应位置为可用图形槽位");
    let field = target.param.clone();
    ensure!(
        !field.is_empty() && !slots.reserved.contains(&field),
        "请为新图形绑定单独的素材字段"
    );
    let image = picture(old, source, lang)?;
    let digest = image.map(|a| a.digest.as_str());
    if value(p, target, lang).is_some() {
        let current = picture(p, target, lang)?;
        ensure!(
            current.map(|a| a.digest.as_str()) == digest,
            "新片已有不同图形，保留现值"
        );
        if let Some(a) = current {
            ensure!(
                crate::memo::file(&a.path, &mut check)? == a.digest,
                "现有图形文件已变化"
            );
        }
        return Ok(event("kept", "保留新片已有的相同图形"));
    }

    ensure!(
        !p.reels
            .values()
            .flat_map(|r| &r.clips)
            .any(|c| c.param == field
                || c.slot
                    .as_ref()
                    .is_some_and(|s| s.visible == field || s.tint == field)),
        "复合片段也使用该字段，请先拆开确认"
    );
    for &i in slots.fields.get(&field).context("未找到图形字段")? {
        let mate = &p.clips[i];
        let donor = *donors
            .get(mate.id.as_str())
            .context("图形字段还有未确认的位置")?;
        ensure!(
            mark(donor) && mark(mate) && !p.protected(mate),
            "同一字段含受保护或不同类型的图层"
        );
        ensure!(
            picture(old, donor, lang)?.map(|a| a.digest.as_str()) == digest,
            "同一字段对应的旧图形不一致，保留新片设置"
        );
    }

    let (v, message) = if let Some(a) = image {
        match link_image(p, a, allow_link, &mut check) {
            Ok(key) => (key, format!("已匹配「{}」", a.name)),
            Err(e) => return Ok(Entry::new(lang, "graphic", "retry", e.to_string())),
        }
    } else {
        (String::new(), "按旧版显示新片原图形".to_owned())
    };
    let i = row(p, lang).unwrap_or_else(|| {
        p.variants
            .push(Map::from([("name".into(), lang.to_owned())]));
        p.variants.len() - 1
    });
    p.variants[i].insert(field, v);
    Ok(event("inherited", &message))
}
