//! The shading both renderers draw with, as WGSL, and (feature `msl`) translated to Metal for a
//! renderer that is not wgpu.

/// The library: `look_*` functions, no entry points. A Bevy app registers it as a shader with
/// `#define_import_path look::shade` put before it.
pub const WGSL: &str = include_str!("shade.wgsl");

/// The library parsed and checked.
#[cfg(any(feature = "msl", test))]
fn module() -> Result<(naga::Module, naga::valid::ModuleInfo), String> {
    let module = naga::front::wgsl::parse_str(WGSL).map_err(|e| e.emit_to_string(WGSL))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|e| format!("{e:?}"))?;
    Ok((module, info))
}

/// The library as Metal Shading Language: functions of the same names, ready to put before a
/// kernel that calls them.
#[cfg(feature = "msl")]
pub fn msl() -> Result<String, String> {
    let (module, info) = module()?;
    let options = naga::back::msl::Options {
        lang_version: (2, 4),
        ..Default::default()
    };
    let (text, _) = naga::back::msl::write_string(
        &module,
        &info,
        &options,
        &naga::back::msl::PipelineOptions::default(),
    )
    .map_err(|e| format!("{e:?}"))?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_library_parses_and_validates() {
        let (module, _) = super::module().unwrap();
        let names: Vec<_> = module
            .functions
            .iter()
            .filter_map(|(_, f)| f.name.clone())
            .collect();
        for want in [
            "look_turn",
            "look_equirect_uv",
            "look_ambient",
            "look_direct",
            "look_reflectance",
            "look_ground_dir",
            "look_tone",
            "look_tone_shoulder",
            "look_highlight",
            "look_normal_xy",
            "look_frame",
        ] {
            assert!(
                names.iter().any(|n| n == want),
                "{want} missing from {names:?}"
            );
        }
        assert!(names.iter().all(|n| n.starts_with("look_")), "{names:?}");
    }
}
