//! #998: a host that shows the plugin name in a narrow field gets "Drum Spike" and
//! "DrumSpike". The AAX wrapper is C++ that this crate does not build, so the test reads the
//! pinned clap-wrapper of `check.sh deps` (read only, from its HEAD), patches a temporary copy,
//! and compiles the two name functions alone.
use std::{env, fs, path::Path, path::PathBuf, process::Command};

const PATCH: &str = "clap-wrapper-0.18.0-aax-short-names.patch";

fn deps() -> PathBuf {
    if let Some(d) = env::var_os("DS_ARA_DEPS") {
        return d.into();
    }
    // $ARA_API_DIR is <deps>/ARA_SDK/ARA_API, the build needs it anyway
    match env::var_os("ARA_API_DIR") {
        Some(d) => Path::new(&d).ancestors().nth(2).unwrap().into(),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join(".deps"),
    }
}

fn run(cmd: &mut Command) -> Vec<u8> {
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

#[test]
fn narrow_host_field_gets_the_clean_short_names() {
    let own = Path::new(env!("CARGO_MANIFEST_DIR"));
    let check = fs::read_to_string(own.join("check.sh")).unwrap();
    let order: Vec<&str> = check
        .lines()
        .filter(|l| l.trim_start().starts_with("git -C $cw apply "))
        .map(|l| l.split("/patches/").nth(1).unwrap().split_whitespace().next().unwrap())
        .collect();
    assert_eq!(order.last(), Some(&PATCH), "check.sh applies {order:?}");

    let tmp = env::temp_dir().join(format!("ds-short-names-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let cw = deps().join("clap-wrapper");
    let pristine = |file: &str| {
        run(Command::new("git")
            .arg("-C")
            .arg(&cw)
            .args(["show", &format!("HEAD:{file}")]))
    };
    let files = [
        "cmake/wrap_aax.cmake",
        "src/detail/aax/plugview.cpp",
        "src/detail/aax/process.cpp",
        "src/detail/aax/util.cpp",
        "src/detail/aax/wrapper.cpp",
        "src/detail/aax/wrapper.h",
    ];
    // the new patch alone on the pristine sources, then all patches in the order of check.sh
    for patches in [&[PATCH][..], &order[..]] {
        let _ = fs::remove_dir_all(&tmp);
        for f in files {
            fs::create_dir_all(tmp.join(f).parent().unwrap()).unwrap();
            fs::write(tmp.join(f), pristine(f)).unwrap();
        }
        // an own repository: inside another one git apply can skip the files without an error
        run(Command::new("git").current_dir(&tmp).args(["init", "-q"]));
        for p in patches {
            run(Command::new("git")
                .current_dir(&tmp)
                .arg("apply")
                .arg(own.join("patches").join(p)));
        }
    }

    let read = |f: &str| fs::read_to_string(tmp.join(f)).unwrap();
    let cut = |text: &str, from: &str, to: &str| {
        let start = text.find(from).expect(from);
        let len = text[start..].find(to).expect(to);
        text[start..start + len].to_string()
    };
    let wrapper = read("src/detail/aax/wrapper.cpp");
    assert!(wrapper.contains("auto list = cleanNames(clapDescriptor->name);"));
    let main = format!(
        "#include <algorithm>\n#include <iostream>\n#include <sstream>\n#include <string>\n\
         #include <vector>\n{}{}\nint main(int, char **argv) {{\n\
         for (const auto &n : cleanNames(argv[1]))\n\
         std::cout << n << '\\n';\n}}\n",
        cut(
            &read("src/detail/aax/util.cpp"),
            "std::vector<std::string> generateShortStrings",
            "// clang_format on"
        ),
        cut(&wrapper, "// ds-short-names begin", "// ds-short-names end"),
    );
    fs::write(tmp.join("main.cpp"), main).unwrap();
    run(Command::new("c++")
        .current_dir(&tmp)
        .args(["-std=c++17", "main.cpp", "-o", "names"]));
    let names = |input: &str| -> Vec<String> {
        String::from_utf8(run(Command::new(tmp.join("names")).arg(input)))
            .unwrap()
            .lines()
            .map(String::from)
            .collect()
    };

    let ara = names("Drum Spike ARA");
    assert_eq!(ara[..2], ["Drum Spike", "DrumSpike"]);
    // #1005: no listed name is longer than the clean name or carries the suffix: a host that takes the longest
    // name shows "Drum Spike" and does not shorten "Drum Spike ARA" by itself
    assert!(
        ara.iter().all(|n| n.len() <= "Drum Spike".len() && !n.contains("ARA")),
        "{ara:?}"
    );
    assert!(ara.len() > 4, "{ara:?}");
    // without the suffix nothing is listed twice by the added names
    let plain = names("Drum Spike");
    assert_eq!(plain[..2], ["Drum Spike", "DrumSpike"]);
    assert_eq!(plain.iter().filter(|n| *n == "DrumSpike").count(), 1);
    fs::remove_dir_all(&tmp).unwrap();
}
