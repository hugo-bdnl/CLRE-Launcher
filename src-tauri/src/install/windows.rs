//! Appels Windows utilisés par l'installation : chiffrement du jeton (DPAPI) et lancement d'un
//! programme avec les droits administrateur (fenêtre d'autorisation de Windows), sans PowerShell.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, LocalFree};
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};

/// Code renvoyé quand l'utilisateur refuse l'autorisation administrateur
pub const ELEVATION_CANCELLED: i32 = 1223;
const SW_HIDE: i32 = 0;

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// Chiffre pour l'utilisateur Windows courant (DPAPI) : illisible depuis un autre compte ou un autre PC.
pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    crypt(data, true)
}

pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    crypt(data, false)
}

fn crypt(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).ok()?,
        pbData: data.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY : tampons d'entrée valides pendant l'appel ; la sortie allouée par Windows est copiée
    // puis libérée avec LocalFree, comme l'exige l'API.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData as _);
        Some(out)
    }
}

/// Lance `exe` en administrateur et attend la fin. Renvoie son code de sortie,
/// ou ELEVATION_CANCELLED si l'autorisation est refusée.
pub fn run_elevated(exe: &Path, params: &str, dir: Option<&Path>) -> i32 {
    let (file, params, verb) = (wide(exe), wide(params), wide("runas"));
    let dir = dir.map(wide);
    // SAFETY : chaînes UTF-16 terminées par 0 et vivantes pendant l'appel ; le processus ouvert est
    // attendu puis son handle fermé.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.lpDirectory = dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            let err = GetLastError();
            return if err == ELEVATION_CANCELLED as u32 {
                ELEVATION_CANCELLED
            } else {
                -1
            };
        }
        if info.hProcess.is_null() {
            return 0;
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        code as i32
    }
}

/// Argument de ligne de commande Windows entre guillemets (règles de CommandLineToArgvW).
pub fn quote_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            c => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chiffre_et_dechiffre() {
        let secret = b"jeton-de-test";
        let enc = protect(secret).expect("chiffrement");
        assert_ne!(enc.as_slice(), secret);
        assert_eq!(unprotect(&enc).as_deref(), Some(&secret[..]));
    }

    #[test]
    fn met_les_arguments_entre_guillemets() {
        assert_eq!(quote_arg(r"C:\GOG Games\Jeu"), r#""C:\GOG Games\Jeu""#);
        assert_eq!(quote_arg(r"C:\dossier\"), r#""C:\dossier\\""#);
        assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
    }
}
