use std::env;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() -> io::Result<()> {
    run_installer()
}

const COMMANDS: &[&str] = &[
    "cava", "rain", "cmatrix", "lava", "pipes", "pixel", "pclock", "tree", "newyear",
];

pub fn run_installer() -> io::Result<()> {
    println!("==================================================");
    println!("  Установка QAnim (без прав администратора)");
    println!("==================================================");

    let exe_path = env::current_exe()?;
    let exe_dir = exe_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let local_app_data = env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| exe_dir.join("appdata"));
    let target_dir = local_app_data.join("QAnim");

    println!("Копирование в {}...", target_dir.display());
    fs::create_dir_all(&target_dir)?;

    let zip_candidate = exe_dir.join("qanim_payload.zip");
    let payload_dir_candidate = exe_dir.join("payload");

    if zip_candidate.exists() {
        extract_zip_archive(&zip_candidate, &target_dir)?;
    } else if payload_dir_candidate.is_dir() {
        copy_dir_recursive(&payload_dir_candidate, &target_dir)?;
    } else {
        println!("Ошибка: файлы программы (qanim_payload.zip или payload/) не найдены рядом с установщиком.");
        wait_enter();
        return Ok(());
    }

    ensure_cmd_shims(&target_dir)?;
    println!("Файлы скопированы.");

    println!("Настройка PATH...");
    match update_user_path(&target_dir) {
        Ok(true) => println!(" PATH обновлен."),
        Ok(false) => println!(" PATH уже содержит эту папку."),
        Err(e) => {
            println!(" Не удалось обновить PATH: {}", e);
            println!(" Можешь добавить вручную: {}", target_dir.display());
        }
    }

    println!(" Создание ярлыка...");
    match create_desktop_shortcut(&target_dir) {
        Ok(()) => println!(" Ярлык создан."),
        Err(e) => println!(" Не удалось создать ярлык: {}", e),
    }

    println!("\n==================================================");
    println!(" Установка завершена!");
    println!(" Программа установлена в: {}", target_dir.display());
    println!(" Ярлык QAnim добавлен на рабочий стол.");
    println!(" Команды cava, cmatrix и т.д. теперь работают в терминале.");
    println!(" Если терминал был открыт - перезапусти, чтобы подхватить PATH.");
    println!("==================================================");
    wait_enter();
    Ok(())
}

fn ensure_cmd_shims(target_dir: &Path) -> io::Result<()> {
    let core_exe = if target_dir.join("qanim-core.exe").exists() {
        "qanim-core.exe"
    } else {
        "qanim.exe"
    };

    for &name in COMMANDS {
        let shim_path = target_dir.join(format!("{name}.cmd"));
        // `newyear` is a friendly alias for the built-in tree animation mode.
        let mode = if name == "newyear" { "tree" } else { name };
        // Rewrite shims so installer updates also fix older command files.
        let content = format!("@echo off\r\n\"%~dp0{core_exe}\" {mode} %*\r\n");
        fs::write(shim_path, content)?;
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let target_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&entry.path(), &target_path)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target_path)?;
        }
    }
    Ok(())
}

/// Читает стандартный ZIP-архив (метод 0 = Store и метод 8 = Deflate через PowerShell/встроенный парсер)
fn extract_zip_archive(zip_path: &Path, target_dir: &Path) -> io::Result<()> {
    // Быстро и надёжно распаковываем через Expand-Archive в PowerShell на Windows,
    // с fallback на встроенный парсер для незажатых (store) архивов
    let status = Command::new("powershell")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &format!(
                "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
                escape_ps_single_quotes(&zip_path.to_string_lossy()),
                escape_ps_single_quotes(&target_dir.to_string_lossy()),
            ),
        ])
        .status();

    if let Ok(st) = status {
        if st.success() {
            return Ok(());
        }
    }

    extract_stored_zip(zip_path, target_dir)
}

fn extract_stored_zip(zip_path: &Path, target_dir: &Path) -> io::Result<()> {
    let mut file = File::open(zip_path)?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;

    let mut pos = 0usize;
    while pos + 30 <= buf.len() {
        let sig = u32::from_le_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]);
        if sig != 0x0403_4b50 {
            break;
        }
        let method = u16::from_le_bytes([buf[pos + 8], buf[pos + 9]]);
        let comp_size = u32::from_le_bytes([buf[pos + 18], buf[pos + 19], buf[pos + 20], buf[pos + 21]]) as usize;
        let name_len = u16::from_le_bytes([buf[pos + 26], buf[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([buf[pos + 28], buf[pos + 29]]) as usize;

        let name_start = pos + 30;
        let name_end = name_start.saturating_add(name_len);
        let data_start = name_end.saturating_add(extra_len);
        let data_end = data_start.saturating_add(comp_size);
        if data_end > buf.len() {
            break;
        }

        let rel_name = String::from_utf8_lossy(&buf[name_start..name_end]).replace('\\', "/");
        let out_path = target_dir.join(rel_name.trim_start_matches('/'));

        if rel_name.ends_with('/') {
            fs::create_dir_all(&out_path)?;
        } else if method == 0 {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)?;
            out.write_all(&buf[data_start..data_end])?;
        } else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Архив сжат Deflate, а PowerShell Expand-Archive не сработал",
            ));
        }

        pos = data_end;
    }
    let _ = Seek::seek(&mut file, SeekFrom::Start(0));
    Ok(())
}

#[cfg(windows)]
fn update_user_path(target_dir: &Path) -> io::Result<bool> {
    use std::mem::zeroed;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::System::Registry::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    let target_str = target_dir.to_string_lossy().to_string();
    let subkey = to_wide("Environment");
    let value_name = to_wide("Path");

    unsafe {
        let mut hkey: HKEY = null_mut();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_READ | KEY_WRITE,
            &mut hkey,
        );
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }

        let mut data_type: u32 = 0;
        let mut size_bytes: u32 = 0;
        let query_res = RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            null(),
            &mut data_type,
            null_mut(),
            &mut size_bytes,
        );

        let mut existing = String::new();
        if query_res == ERROR_SUCCESS && size_bytes >= 2 {
            let mut wbuf = vec![0u16; (size_bytes as usize) / 2];
            let read_res = RegQueryValueExW(
                hkey,
                value_name.as_ptr(),
                null(),
                &mut data_type,
                wbuf.as_mut_ptr() as *mut u8,
                &mut size_bytes,
            );
            if read_res == ERROR_SUCCESS {
                let len = wbuf.iter().position(|&c| c == 0).unwrap_or(wbuf.len());
                existing = String::from_utf16_lossy(&wbuf[..len]);
            }
        }

        let mut parts: Vec<String> = if existing.is_empty() {
            Vec::new()
        } else {
            existing.split(';').map(|s| s.to_string()).collect()
        };

        let already_present = parts
            .iter()
            .any(|p| p.trim().eq_ignore_ascii_case(target_str.trim()));

        if already_present {
            RegCloseKey(hkey);
            return Ok(false);
        }

        parts.push(target_str);
        let new_path = parts.join(";");
        let wide_val = to_wide(&new_path);
        let byte_len = (wide_val.len() * 2) as u32;

        let set_res = RegSetValueExW(
            hkey,
            value_name.as_ptr(),
            0,
            REG_EXPAND_SZ,
            wide_val.as_ptr() as *const u8,
            byte_len,
        );
        RegCloseKey(hkey);

        if set_res != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(set_res as i32));
        }

        let mut result: usize = 0;
        let env_wide = to_wide("Environment");
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            env_wide.as_ptr() as LPARAM,
            SMTO_ABORTIFHUNG,
            2000,
            &mut result,
        );
        let _ = zeroed::<MSG>();
        Ok(true)
    }
}

#[cfg(not(windows))]
fn update_user_path(_target_dir: &Path) -> io::Result<bool> {
    Ok(false)
}

fn create_desktop_shortcut(target_dir: &Path) -> io::Result<()> {
    let user_profile = env::var("USERPROFILE").map_err(|e| io::Error::new(io::ErrorKind::NotFound, e))?;
    let shortcut_path = PathBuf::from(user_profile).join("Desktop").join("QAnim.lnk");
    let target_exe = if target_dir.join("QAnim.exe").exists() {
        target_dir.join("QAnim.exe")
    } else {
        target_dir.join("qanim.exe")
    };

    let ps_script = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         $s = $ws.CreateShortcut('{}'); \
         $s.TargetPath = '{}'; \
         $s.WorkingDirectory = '{}'; \
         $s.Save()",
        escape_ps_single_quotes(&shortcut_path.to_string_lossy()),
        escape_ps_single_quotes(&target_exe.to_string_lossy()),
        escape_ps_single_quotes(&target_dir.to_string_lossy()),
    );

    let out = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &ps_script])
        .output()?;

    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string()))
    }
}

fn escape_ps_single_quotes(s: &str) -> String {
    s.replace('\'', "''")
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wait_enter() {
    print!("\nНажми Enter, чтобы выйти...");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let _ = io::stdin().read_line(&mut line);
}