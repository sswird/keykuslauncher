//! Dumps what the launcher reads from a game jar: art <data root> <version> <output dir>

use keykus::gameart;
use keykus::paths::Paths;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let paths = Paths { root: args[1].clone().into() };
    let out = std::path::PathBuf::from(&args[3]);
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("mcfont.ttf"), gameart::font(&paths).expect("font")).unwrap();
    for face in 0..4 {
        std::fs::write(out.join(format!("panorama_{face}.png")), gameart::panorama(&paths, &args[2], face).expect("panorama")).unwrap();
    }
}
