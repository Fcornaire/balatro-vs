use std::{
    env::var,
    fs::{self, copy, read_dir, ReadDir},
    path::Path,
};

#[cfg(target_os = "windows")]
fn main() {
    println!("cargo:rerun-if-changed=NULL");
    keep_android_lib_loaded();

    if var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let paths = read_dir("../patchs").unwrap();
    let profile = var("PROFILE").unwrap_or_else(|_| "debug".to_string());

    copy_patches(
        paths,
        "balatro-vs\\lovely".to_string(),
        format!("target\\{}\\", profile),
    );

    if profile == "release" {
        let bvs_config_path =
            Path::new(&format!("target\\{}\\balatro-vs\\lovely", profile)).join("bvs.json");

        if bvs_config_path.exists() {
            update_bvs_json(&bvs_config_path, "wss", "live.balatro-vs-matchmaking.eu", 0);
        }
    }

    if profile == "debug" && var("BALATRO_GAME_PATH").is_ok() {
        let appdata = var("APPDATA").unwrap();

        let paths = read_dir("../patchs").unwrap();

        copy_patches(
            paths,
            "\\Balatro\\Mods\\balatro-vs\\lovely".to_string(),
            appdata.clone(),
        );

        let src = Path::new("target/debug/bvs.dll");
        let dst = format!("{}\\Balatro\\Mods\\balatro-vs\\lovely\\bvs.dll", appdata);
        let newer = match (fs::metadata(src), fs::metadata(&dst)) {
            (Ok(s), Ok(d)) => match (s.modified(), d.modified()) {
                (Ok(s), Ok(d)) => s > d,
                _ => false,
            },
            (Ok(_), Err(_)) => true,
            _ => false,
        };
        if newer {
            if let Err(e) = copy(src, &dst) {
                println!("cargo:warning=could not install bvs.dll to {dst}: {e}");
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn main() {
    keep_android_lib_loaded();
}

fn keep_android_lib_loaded() {
    if var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-z,nodelete");
    }
}

fn copy_patches(to_copy: ReadDir, target_path: String, target_dir: String) {
    fs::create_dir_all(format!("{}{}", target_dir, target_path)).unwrap();

    for path in to_copy {
        let path = path.unwrap().path();
        let file_name = path.file_name().unwrap();
        let file_name = file_name.to_str().unwrap();
        let dest = format!("{}{}\\{}", target_dir, target_path, file_name);

        fs::copy(path, dest).unwrap();
    }
}

fn update_bvs_json(path: &Path, protocol: &str, host: &str, port: u16) {
    let content = fs::read_to_string(path).expect("Failed to read bvs.json");

    // protocol
    let content = content.replace(
        r#""protocol": "ws""#,
        &format!(r#""protocol": "{}""#, protocol),
    );

    // host
    let content = content.replace(r#""host": "localhost""#, &format!(r#""host": "{}""#, host));

    // port
    let content = content.replace(r#""port": 3536"#, &format!(r#""port": {}"#, port));

    fs::write(path, content).expect("Failed to write updated bvs.json");
}
