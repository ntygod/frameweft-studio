//! Compare the first source of each project. Prints observations, never edits.
use anyhow::{Context, Result};
use frameweft::{migration, model::Project};
fn main() -> Result<()> {
    let mut paths = std::env::args_os().skip(1);
    let mut read = || -> Result<Project> {
        let path = paths.next().context("compare_sources OLD.fw NEW.fw")?;
        Project::load(std::path::Path::new(&path))
    };
    let a = read()?;
    let b = read()?;
    let first = |p: &Project| {
        p.clips
            .iter()
            .find(|c| c.parent.is_empty() && matches!(c.kind.as_str(), "video" | "image"))
            .map(|c| c.id.clone())
            .context("no source clip")
    };
    let result = migration::compare(&a, &first(&a)?, &b, &first(&b)?, |_| Ok(()))?;
    println!("{result}");
    Ok(())
}
