//! What this PC is made of, read from the registry and Windows APIs.
//! Everything here works without administrator rights and starts no other program.

use serde::Serialize;
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
use windows_sys::Win32::System::TpmBaseServices::{Tbsi_GetDeviceInfo, TPM_DEVICE_INFO};

const BIOS_KEY: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
const CPU_KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
const WINDOWS_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const SECURE_BOOT_KEY: &str = r"SYSTEM\CurrentControlSet\Control\SecureBoot\State";
const GPU_CLASS_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
const GPU_SLOTS: u32 = 10;
const FIRST_WINDOWS_11_BUILD: u32 = 22000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub cpu: Option<String>,
    pub gpu: Option<String>,
    pub board: Option<String>,
    pub board_brand: Option<String>,
    pub windows: Option<String>,
    /// The TPM's major version; none when the PC reports no TPM.
    pub tpm: Option<u32>,
    /// None on PCs that boot without UEFI.
    pub secure_boot: Option<bool>,
    pub uptime_secs: u64,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn registry_text(key: &str, value: &str) -> Option<String> {
    let (key, value) = (wide(key), wide(value));
    let mut buffer = [0u16; 512];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: both names are NUL-terminated and `size` is the real length of `buffer` in bytes.
    let status = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut size)
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let length = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..length]).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn registry_number(key: &str, value: &str) -> Option<u32> {
    let (key, value) = (wide(key), wide(value));
    let mut number = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: both names are NUL-terminated and `number` holds exactly the DWORD asked for.
    let status = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), value.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut number as *mut u32).cast(), &mut size)
    };
    (status == ERROR_SUCCESS).then_some(number)
}

/// Board makers leave these behind when they don't fill the field in.
fn real_value(text: Option<String>) -> Option<String> {
    text.filter(|t| {
        let t = t.to_lowercase();
        !["to be filled", "default string", "system manufacturer", "system product", "not applicable", "o.e.m"].iter().any(|junk| t.contains(junk))
    })
}

/// The name people actually call a board maker.
fn short_brand(maker: &str) -> String {
    let lower = maker.to_lowercase();
    for (needle, brand) in [("asustek", "ASUS"), ("asus", "ASUS"), ("micro-star", "MSI"), ("msi", "MSI"), ("gigabyte", "Gigabyte"), ("asrock", "ASRock"), ("biostar", "Biostar"), ("evga", "EVGA"), ("hewlett", "HP"), ("lenovo", "Lenovo"), ("dell", "Dell"), ("acer", "Acer")] {
        if lower.contains(needle) {
            return brand.to_string();
        }
    }
    maker.split([',', ' ']).next().unwrap_or(maker).to_string()
}

fn board_name(brand: &str, product: &str) -> String {
    if product.to_lowercase().starts_with(&brand.to_lowercase()) {
        product.to_string()
    } else {
        format!("{brand} {product}")
    }
}

/// The card games actually use: a dedicated one over integrated graphics, and never a virtual adapter.
fn pick_gpu(names: Vec<String>) -> Option<String> {
    const SKIP: [&str; 6] = ["microsoft basic", "virtual", "remote", "parsec", "displaylink", "citrix"];
    let usable = names.into_iter().filter(|n| {
        let n = n.to_lowercase();
        !SKIP.iter().any(|s| n.contains(s))
    });
    usable.min_by_key(|n| {
        let n = n.to_lowercase();
        if n.contains("geforce") || n.contains("rtx") || n.contains("gtx") || n.contains("radeon rx") || n.contains("arc a") || n.contains("arc b") {
            0
        } else if n.contains("radeon") {
            1
        } else {
            2
        }
    })
}

fn windows_name(build: u32, edition: Option<String>, release: Option<String>) -> String {
    // Windows 11 still reports "Windows 10" in ProductName, so the build number decides.
    let edition = edition.unwrap_or_else(|| "Windows".to_string());
    let name = if build >= FIRST_WINDOWS_11_BUILD { edition.replace("Windows 10", "Windows 11") } else { edition };
    match release {
        Some(release) => format!("{name} ({release})"),
        None => name,
    }
}

fn tpm_version() -> Option<u32> {
    let mut info = TPM_DEVICE_INFO { structVersion: 1, tpmVersion: 0, tpmInterfaceType: 0, tpmImpRevision: 0 };
    // SAFETY: the size passed is that of `info`, which outlives the call.
    let status = unsafe { Tbsi_GetDeviceInfo(std::mem::size_of::<TPM_DEVICE_INFO>() as u32, (&mut info as *mut TPM_DEVICE_INFO).cast()) };
    match (status, info.tpmVersion) {
        (0, 1) => Some(1),
        (0, 2) => Some(2),
        _ => None,
    }
}

pub fn read() -> SystemInfo {
    let maker = real_value(registry_text(BIOS_KEY, "BaseBoardManufacturer"));
    let product = real_value(registry_text(BIOS_KEY, "BaseBoardProduct"));
    let board_brand = maker.as_deref().map(short_brand);
    let board = match (&board_brand, &product) {
        (Some(brand), Some(product)) => Some(board_name(brand, product)),
        (None, Some(product)) => Some(product.clone()),
        (Some(brand), None) => Some(brand.clone()),
        (None, None) => None,
    };
    let gpus = (0..GPU_SLOTS).filter_map(|i| registry_text(&format!(r"{GPU_CLASS_KEY}\{i:04}"), "DriverDesc")).collect();
    let build = registry_text(WINDOWS_KEY, "CurrentBuild").and_then(|b| b.parse().ok()).unwrap_or(0);
    SystemInfo {
        cpu: registry_text(CPU_KEY, "ProcessorNameString"),
        gpu: pick_gpu(gpus),
        board,
        board_brand,
        windows: Some(windows_name(build, registry_text(WINDOWS_KEY, "ProductName"), registry_text(WINDOWS_KEY, "DisplayVersion"))),
        tpm: tpm_version(),
        secure_boot: registry_number(SECURE_BOOT_KEY, "UEFISecureBootEnabled").map(|v| v != 0),
        uptime_secs: sysinfo::System::uptime(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_names_read_the_way_people_say_them() {
        assert_eq!(short_brand("ASUSTeK COMPUTER INC."), "ASUS");
        assert_eq!(short_brand("Micro-Star International Co., Ltd."), "MSI");
        assert_eq!(short_brand("Gigabyte Technology Co., Ltd."), "Gigabyte");
        assert_eq!(board_name("ASUS", "ROG STRIX Z690-F GAMING"), "ASUS ROG STRIX Z690-F GAMING");
        assert_eq!(board_name("MSI", "MSI MAG B550"), "MSI MAG B550");
    }

    #[test]
    fn placeholder_board_fields_count_as_empty() {
        assert_eq!(real_value(Some("To be filled by O.E.M.".into())), None);
        assert_eq!(real_value(Some("Default string".into())), None);
        assert_eq!(real_value(Some("B550 AORUS".into())).as_deref(), Some("B550 AORUS"));
    }

    #[test]
    fn the_dedicated_card_wins_and_virtual_adapters_never_do() {
        let picked = pick_gpu(vec!["Intel(R) UHD Graphics 770".into(), "Parsec Virtual Display Adapter".into(), "NVIDIA GeForce RTX 3060".into()]);
        assert_eq!(picked.as_deref(), Some("NVIDIA GeForce RTX 3060"));
        assert_eq!(pick_gpu(vec!["Microsoft Basic Display Adapter".into()]), None);
    }

    #[test]
    fn windows_11_is_named_by_its_build_number() {
        assert_eq!(windows_name(26100, Some("Windows 10 Pro".into()), Some("24H2".into())), "Windows 11 Pro (24H2)");
        assert_eq!(windows_name(19045, Some("Windows 10 Home".into()), Some("22H2".into())), "Windows 10 Home (22H2)");
    }

    #[test]
    fn this_pc_can_be_read() {
        let info = read();
        println!("{}", serde_json::to_string_pretty(&info).unwrap());
        assert!(info.cpu.is_some());
        assert!(info.uptime_secs > 0);
    }
}
