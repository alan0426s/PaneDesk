//! 控制中心扩展：Wi-Fi / 蓝牙无线电开关、蓝牙设备列表。
//!
//! 这些能力在 .NET 4.8 里走 WinRT 投影很麻烦，GlassBoard 的做法是起一个常驻
//! PowerShell 桥（JSON 行协议）。这里简化为**按需一次性 PowerShell**：
//! - 状态读取缓存 10 秒，避免每次轮询都拉起进程；
//! - 开关 / 取消配对后清缓存；
//! - 脚本全静态（只有校验过的 kind 和转义后的设备 ID 拼进去），无注入面。

use std::os::windows::process::CommandExt;
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Serialize;

fn run_ps(script: &str) -> Result<String, String> {
    let full = format!(
        "[Console]::OutputEncoding=[Text.Encoding]::UTF8;$ErrorActionPreference='SilentlyContinue';\n{script}"
    );
    let utf16: Vec<u8> = full.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(utf16);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let out = std::process::Command::new("powershell.exe")
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-EncodedCommand",
                &encoded,
            ])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdin(Stdio::null())
            .output();
        let _ = tx.send(out);
    });
    let out = rx
        .recv_timeout(Duration::from_secs(8))
        .map_err(|_| "PowerShell 超时".to_string())?
        .map_err(|e| format!("启动 PowerShell 失败: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

const PS_PRELUDE: &str = r#"
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
function Await($op, $resultType) {
  $t = $asTaskGeneric.MakeGenericMethod($resultType)
  $task = $t.Invoke($null, @($op))
  $task.Wait(-1) | Out-Null
  return $task.Result
}
[Windows.Devices.Radios.Radio, Windows.Devices.Radios, ContentType = WindowsRuntime] | Out-Null
[Windows.Devices.Enumeration.DeviceInformation, Windows.Devices.Enumeration, ContentType = WindowsRuntime] | Out-Null
[Windows.Devices.Bluetooth.BluetoothDevice, Windows.Devices.Bluetooth, ContentType = WindowsRuntime] | Out-Null
$radioListType = [System.Collections.Generic.IReadOnlyList``1].MakeGenericType([Windows.Devices.Radios.Radio])
function Get-Radio([int]$kind) {
  try {
    $radios = Await ([Windows.Devices.Radios.Radio]::GetRadiosAsync()) $radioListType
    return ($radios | Where-Object { $_.Kind -eq $kind } | Select-Object -First 1)
  } catch { return $null }
}
function Radio-State($r) {
  if ($null -eq $r) { return 'absent' }
  if ($r.State -eq [Windows.Devices.Radios.RadioState]::On) { return 'on' }
  return 'off'
}
"#;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CcExtra {
    /// "on" | "off" | "absent"
    pub wifi_radio: String,
    pub bt_radio: String,
}

impl Default for CcExtra {
    fn default() -> Self {
        Self {
            wifi_radio: "absent".into(),
            bt_radio: "absent".into(),
        }
    }
}

static EXTRA_CACHE: LazyLock<Mutex<Option<(Instant, CcExtra)>>> = LazyLock::new(|| Mutex::new(None));

fn invalidate() {
    if let Ok(mut cache) = EXTRA_CACHE.lock() {
        *cache = None;
    }
}

fn extra_uncached() -> Result<CcExtra, String> {
    let script = format!(
        "{PS_PRELUDE}\n@{{ wifi = (Radio-State (Get-Radio 1)); bt = (Radio-State (Get-Radio 3)) }} | ConvertTo-Json -Compress"
    );
    let out = run_ps(&script)?;
    let line = out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("{}");
    let v: serde_json::Value =
        serde_json::from_str(line.trim()).map_err(|e| format!("解析无线电状态失败: {e}"))?;
    Ok(CcExtra {
        wifi_radio: v["wifi"].as_str().unwrap_or("absent").to_string(),
        bt_radio: v["bt"].as_str().unwrap_or("absent").to_string(),
    })
}

#[tauri::command]
pub fn cc_extra() -> CcExtra {
    if let Ok(cache) = EXTRA_CACHE.lock() {
        if let Some((at, value)) = cache.as_ref() {
            if at.elapsed() < Duration::from_secs(10) {
                return value.clone();
            }
        }
    }
    let value = extra_uncached().unwrap_or_default();
    if let Ok(mut cache) = EXTRA_CACHE.lock() {
        *cache = Some((Instant::now(), value.clone()));
    }
    value
}

#[tauri::command]
pub fn cc_set_radio(kind: String, on: bool) -> Result<(), String> {
    let kind_num = match kind.as_str() {
        "wifi" => 1,
        "bt" => 3,
        _ => return Err("未知无线电类型".into()),
    };
    let state = if on { "On" } else { "Off" };
    let script = format!(
        "{PS_PRELUDE}\n$t = Get-Radio {kind_num}\nif ($null -eq $t) {{ @{{ ok = $false; err = 'absent' }} | ConvertTo-Json -Compress }} else {{\n$s = Await ($t.SetStateAsync([Windows.Devices.Radios.RadioState]::{state})) ([Windows.Devices.Radios.RadioAccessStatus])\nif ($s -eq [Windows.Devices.Radios.RadioAccessStatus]::Allowed) {{ @{{ ok = $true }} | ConvertTo-Json -Compress }} else {{ @{{ ok = $false; err = \"$s\" }} | ConvertTo-Json -Compress }}\n}}"
    );
    let out = run_ps(&script)?;
    let line = out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("{}");
    let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap_or_default();
    invalidate();
    if v["ok"].as_bool().unwrap_or(false) {
        Ok(())
    } else {
        Err(format!(
            "切换失败: {}",
            v["err"].as_str().unwrap_or("系统拒绝")
        ))
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BtDevice {
    pub id: String,
    pub name: String,
    pub connected: bool,
}

#[tauri::command]
pub fn cc_bt_devices() -> Vec<BtDevice> {
    let script = format!(
        "{PS_PRELUDE}\n$sel = [Windows.Devices.Bluetooth.BluetoothDevice]::GetDeviceSelectorFromPairingState($true)\n$coll = Await ([Windows.Devices.Enumeration.DeviceInformation]::FindAllAsync($sel)) ([Windows.Devices.Enumeration.DeviceInformationCollection])\n$out = @()\nforeach ($d in $coll) {{\n  $connected = $false\n  try {{ $bd = Await ([Windows.Devices.Bluetooth.BluetoothDevice]::FromIdAsync($d.Id)) ([Windows.Devices.Bluetooth.BluetoothDevice]); if ($bd) {{ $connected = ($bd.ConnectionStatus -eq [Windows.Devices.Bluetooth.BluetoothConnectionStatus]::Connected) }} }} catch {{}}\n  $name = [string]$d.Name; if ([string]::IsNullOrWhiteSpace($name)) {{ $name = '(未命名设备)' }}\n  $out += @{{ id = $d.Id; name = $name; connected = $connected }}\n}}\nConvertTo-Json -InputObject @($out) -Compress"
    );
    let Ok(out) = run_ps(&script) else {
        return Vec::new();
    };
    let line = out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("[]");
    let v: serde_json::Value = serde_json::from_str(line.trim()).unwrap_or_default();
    let arr = if v.is_array() {
        v.as_array().cloned().unwrap_or_default()
    } else if v.is_object() {
        vec![v]
    } else {
        Vec::new()
    };
    let mut list = Vec::new();
    for item in arr {
        let id = item["id"].as_str().unwrap_or("").to_string();
        if id.is_empty() {
            continue;
        }
        list.push(BtDevice {
            id,
            name: item["name"].as_str().unwrap_or("(未命名设备)").to_string(),
            connected: item["connected"].as_bool().unwrap_or(false),
        });
    }
    list.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.cmp(&b.name)));
    list
}

#[tauri::command]
pub fn cc_bt_unpair(id: String) -> Result<(), String> {
    let safe = id.replace('\'', "''");
    let script = format!(
        "{PS_PRELUDE}\n$bd = Await ([Windows.Devices.Bluetooth.BluetoothDevice]::FromIdAsync('{safe}')) ([Windows.Devices.Bluetooth.BluetoothDevice])\nif ($null -eq $bd) {{ 'absent' }} else {{ Await ($bd.UnpairAsync()) ([bool]) | Out-Null; 'ok' }}"
    );
    let out = run_ps(&script)?;
    if out.contains("ok") {
        Ok(())
    } else {
        Err("取消配对失败".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_extra_state() {
        let e = extra_uncached();
        eprintln!("[ccx] extra = {e:?}");
        let _ = cc_extra();
    }

    #[test]
    fn lists_bt_devices() {
        let list = cc_bt_devices();
        eprintln!("[ccx] bt devices = {list:?}");
    }
}
