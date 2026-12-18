use ico::{IconDir, IconDirEntry, IconImage, ResourceType};
use resvg::{tiny_skia, usvg};
use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = "assets/pointer-jelly-fill.svg";
    println!("cargo:rerun-if-changed={source}");
    let svg = fs::read_to_string(source)?;
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut rc = String::new();
    // The first group is the file icon shown by Explorer.
    for (id, fill) in [(101, "#E6F0FF"), (102, "#FFFFFF")] {
        let mut group = IconDir::new(ResourceType::Icon);
        for size in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256] {
            let outline = if id == 101 {
                format!(
                    r##"stroke="#387BAA" stroke-width="{}" stroke-linejoin="round""##,
                    (24.0 / size as f32).max(0.5)
                )
            } else {
                String::new()
            };
            let image = svg
                .replace("currentColor", fill)
                .replace("<path ", &format!("<path {outline} "));
            let tree = usvg::Tree::from_str(&image, &usvg::Options::default())?;
            let mut pixmap = tiny_skia::Pixmap::new(size, size).unwrap();
            let scale = size as f32 / tree.size().width();
            resvg::render(
                &tree,
                tiny_skia::Transform::from_scale(scale, scale),
                &mut pixmap.as_mut(),
            );
            let mut rgba = Vec::with_capacity((size * size * 4) as usize);
            for pixel in pixmap.pixels() {
                let p = pixel.demultiply();
                rgba.extend([p.red(), p.green(), p.blue(), p.alpha()]);
            }
            group.add_entry(IconDirEntry::encode(&IconImage::from_rgba_data(
                size, size, rgba,
            ))?);
        }
        let path = out.join(format!("pointer-{id}.ico"));
        group.write(fs::File::create(&path)?)?;
        rc.push_str(&format!(
            "{id} ICON \"{}\"\n",
            path.display().to_string().replace('\\', "/")
        ));
    }
    let resource = out.join("icons.rc");
    fs::write(&resource, rc)?;
    embed_resource::compile(resource, embed_resource::NONE).manifest_required()?;
    Ok(())
}
