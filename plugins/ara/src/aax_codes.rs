//! #833: the fixed AAX codes of the plugin. An AAX build (clap-wrapper, not part of this repository) asks the CLAP
//! entry for `clap.plugin-factory-info-as-aax/1` and describes the plugin to Pro Tools with the answer. Without it the
//! wrapper makes the codes from a hash of the vendor name and the plugin id.
//!
//! A saved session holds these codes. Do not change one after a release: the session would no longer find the plugin.
//! The structs follow `include/clapwrapper/aax.h` of clap-wrapper 0.18.0 (MIT). No file of the AAX SDK is needed.
use super::guard;
use std::ffi::{c_char, c_void};

/// The id `get_factory` answers with [`FACTORY_INFO`].
pub const FACTORY_INFO_ID: &[u8] = b"clap.plugin-factory-info-as-aax/1";

/// A four-character code: the first character is the highest byte.
const fn fourcc(c: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*c)
}
/// The manufacturer code, registered with Avid; the Audio Unit has the same (`au/CMakeLists.txt`).
pub const MANUFACTURER: u32 = fourcc(b"CBVl");
/// The product code, the same as the subtype of the Audio Unit.
pub const PRODUCT: u32 = fourcc(b"DsAr");
/// The code of the mono version of the plugin.
pub const PLUGIN_MONO: u32 = fourcc(b"DsA1");
/// Mono as a stem format: the index (0) in the high half, the number of channels (1) in the low half.
const STEM_MONO: u32 = 1;
/// The code of the stereo version of the plugin.
pub const PLUGIN_STEREO: u32 = fourcc(b"DsA2");
/// Stereo as a stem format: the index (1) in the high half, the number of channels (2) in the low half.
const STEM_STEREO: u32 = (1 << 16) | 2;

#[repr(C)]
pub struct StemConfig {
    pub name: *const c_char,
    pub format_in: u32,
    pub format_out: u32,
    pub plugin_id: u32,
}
#[repr(C)]
pub struct PluginInfo {
    /// The category; 0 = the wrapper reads the features of the CLAP descriptor.
    pub aax_features: u32,
    pub id_manufacturer: u32,
    pub id_product: u32,
    pub midi_in_name: *const c_char,
    pub midi_out_name: *const c_char,
    pub midi_in_channel_mask: u32,
    pub midi_out_channel_mask: u32,
    pub get_num_stem_configs: Option<unsafe extern "C" fn() -> u32>,
    pub get_stem_config: Option<unsafe extern "C" fn(index: u32) -> *const StemConfig>,
}
#[repr(C)]
pub struct FactoryInfo {
    pub package_name: *const c_char,
    pub package_manufacturer: *const c_char,
    pub package_version: u32,
    pub get_aax_info: Option<unsafe extern "C" fn(*const FactoryInfo, index: u32) -> *const PluginInfo>,
    /// `bool (const clap_plugin_t *, const clap_audio_port_configuration_request *, uint32_t)`
    pub can_apply_configuration: Option<unsafe extern "C" fn(*const c_void, *const c_void, u32) -> bool>,
}
// constant data: the pointers are string constants and functions
unsafe impl Sync for StemConfig {}
unsafe impl Sync for PluginInfo {}
unsafe impl Sync for FactoryInfo {}

/// The two port configurations of the plugin (`requested_channels`): mono and stereo, each with its own code.
static STEMS: [StemConfig; 2] = [
    StemConfig {
        name: c"Mono".as_ptr(),
        format_in: STEM_MONO,
        format_out: STEM_MONO,
        plugin_id: PLUGIN_MONO,
    },
    StemConfig {
        name: c"Stereo".as_ptr(),
        format_in: STEM_STEREO,
        format_out: STEM_STEREO,
        plugin_id: PLUGIN_STEREO,
    },
];
static PLUGIN_INFO: PluginInfo = PluginInfo {
    aax_features: 0,
    id_manufacturer: MANUFACTURER,
    id_product: PRODUCT,
    midi_in_name: std::ptr::null(),
    midi_out_name: std::ptr::null(),
    midi_in_channel_mask: 0,
    midi_out_channel_mask: 0,
    get_num_stem_configs: Some(stem_count),
    get_stem_config: Some(stem_get),
};
pub static FACTORY_INFO: FactoryInfo = FactoryInfo {
    package_name: c"Drum Spike ARA".as_ptr(),
    package_manufacturer: c"Cherry Blossom Valley".as_ptr(),
    package_version: version_number(env!("CARGO_PKG_VERSION")),
    get_aax_info: Some(info_get),
    can_apply_configuration: Some(can_apply),
};

/// "0.9.35" as 0x00000923: one byte each for the second and the third part, the first part above them.
const fn version_number(v: &str) -> u32 {
    let (b, mut i, mut part, mut out) = (v.as_bytes(), 0, 0u32, 0u32);
    while i < b.len() && (b[i] == b'.' || b[i].is_ascii_digit()) {
        if b[i] == b'.' {
            out = (out << 8) | part;
            part = 0;
        } else {
            part = part * 10 + (b[i] - b'0') as u32;
        }
        i += 1;
    }
    (out << 8) | part
}

unsafe extern "C" fn stem_count() -> u32 {
    guard("aax stem_count", 0, move || STEMS.len() as u32)
}
unsafe extern "C" fn stem_get(index: u32) -> *const StemConfig {
    guard("aax stem_get", std::ptr::null(), move || {
        STEMS.get(index as usize).map_or(std::ptr::null(), |s| s as *const _)
    })
}
unsafe extern "C" fn info_get(_f: *const FactoryInfo, index: u32) -> *const PluginInfo {
    guard("aax info_get", std::ptr::null(), move || {
        if index == 0 {
            &PLUGIN_INFO as *const _
        } else {
            std::ptr::null()
        }
    })
}
/// The same answer as `can_apply_configuration` of the CLAP extension.
unsafe extern "C" fn can_apply(_p: *const c_void, r: *const c_void, n: u32) -> bool {
    guard("aax can_apply", false, move || {
        super::requested_channels(r.cast(), n).is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    fn factory(id: &CStr) -> *const c_void {
        unsafe { (crate::clap_entry.get_factory.unwrap())(id.as_ptr()) }
    }

    #[test]
    fn the_entry_answers_with_the_registered_codes() {
        let p = factory(c"clap.plugin-factory-info-as-aax/1") as *const FactoryInfo;
        assert!(!p.is_null());
        unsafe {
            let f = &*p;
            assert_eq!(CStr::from_ptr(f.package_name).to_str().unwrap(), "Drum Spike ARA");
            assert_eq!(
                CStr::from_ptr(f.package_manufacturer).to_str().unwrap(),
                "Cherry Blossom Valley"
            );
            assert_eq!(f.package_version, version_number(env!("CARGO_PKG_VERSION")));
            let get = f.get_aax_info.unwrap();
            assert!(get(p, 1).is_null(), "the factory has one plugin");
            let i = &*get(p, 0);
            assert_eq!(
                i.id_manufacturer, 0x4342_566C,
                "CBVl, registered with Avid: a saved session holds it"
            );
            assert_eq!(i.id_product, 0x4473_4172, "DsAr: a saved session holds it");
            assert!(i.midi_in_name.is_null() && i.midi_out_name.is_null());
            let n = i.get_num_stem_configs.unwrap()();
            assert_eq!(n, 2);
            let stem = i.get_stem_config.unwrap();
            let s = &*stem(0);
            assert_eq!(CStr::from_ptr(s.name).to_str().unwrap(), "Mono");
            assert_eq!((s.format_in, s.format_out), (1, 1));
            assert_eq!(s.plugin_id, 0x4473_4131, "DsA1: a saved session holds it");
            assert!(stem(n).is_null());
        }
    }

    #[test]
    fn the_stem_list_has_mono_and_stereo_with_their_own_codes() {
        let p = factory(c"clap.plugin-factory-info-as-aax/1") as *const FactoryInfo;
        unsafe {
            let i = &*(*p).get_aax_info.unwrap()(p, 0);
            assert_eq!(i.get_num_stem_configs.unwrap()(), 2);
            let get = i.get_stem_config.unwrap();
            let (mono, stereo) = (&*get(0), &*get(1));
            assert_eq!(CStr::from_ptr(stereo.name).to_str().unwrap(), "Stereo");
            assert_eq!((stereo.format_in, stereo.format_out), (0x0001_0002, 0x0001_0002));
            assert_eq!(stereo.plugin_id, 0x4473_4132, "DsA2: a saved session holds it");
            assert_ne!(mono.plugin_id, stereo.plugin_id);
        }
    }

    #[test]
    fn the_factory_info_accepts_the_configurations_of_the_stem_list() {
        use clap_sys::ext::audio_ports::{CLAP_PORT_MONO, CLAP_PORT_STEREO};
        use clap_sys::ext::configurable_audio_ports::clap_audio_port_configuration_request as Request;
        let p = factory(c"clap.plugin-factory-info-as-aax/1") as *const FactoryInfo;
        let can = unsafe { (*p).can_apply_configuration.unwrap() };
        let ask = |channels: u32, port_type: &CStr| {
            let r = [true, false].map(|is_input| Request {
                is_input,
                port_index: 0,
                channel_count: channels,
                port_type: port_type.as_ptr(),
                port_details: std::ptr::null(),
            });
            unsafe { can(std::ptr::null(), r.as_ptr().cast(), 2) }
        };
        assert!(ask(1, CLAP_PORT_MONO));
        assert!(ask(2, CLAP_PORT_STEREO));
        assert!(!ask(3, c"surround"));
        assert!(!unsafe { can(std::ptr::null(), std::ptr::null(), 0) });
    }

    #[test]
    fn the_codes_are_the_codes_of_the_audio_unit() {
        let au = include_str!("../au/CMakeLists.txt");
        let chars = |c: u32| String::from_utf8(c.to_be_bytes().to_vec()).unwrap();
        assert!(au.contains(&format!("set(DS_AU_MANUFACTURER \"{}\")", chars(MANUFACTURER))));
        assert!(au.contains(&format!("set(DS_AU_SUBTYPE \"{}\")", chars(PRODUCT))));
    }

    #[test]
    fn an_unknown_factory_id_answers_null() {
        assert!(factory(c"clap.plugin-factory-info-as-aax/2").is_null());
        assert!(factory(c"").is_null());
    }

    #[test]
    fn the_version_is_one_number_that_grows() {
        assert_eq!(version_number("0.9.35"), 0x0000_0923);
        assert_eq!(version_number("1.0.0"), 0x0001_0000);
        assert!(version_number("0.10.0") > version_number("0.9.200"));
        assert_eq!(version_number("1.2.3-rc1"), version_number("1.2.3"));
    }
}
