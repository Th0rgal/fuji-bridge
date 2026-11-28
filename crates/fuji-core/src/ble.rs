use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Fujifilm BLE GATT table (verified against X100VI fw 1.32, furble, libfuji, fffw, XApp).
pub struct FujiBle;

impl FujiBle {
    pub const COMPANY_ID: u16 = 0x04d8;

    // Secure pairing (X100VI fw >= 1.31): read STATUS, write back with last byte 0x20, then identify.
    pub const SECURE_PAIR_SERVICE: Uuid = Uuid::from_u128(0x123d8f06_62a1_4935_9322_833c531ee225);
    pub const SECURE_STATUS: Uuid = Uuid::from_u128(0xf557d96b_8284_4667_8793_b971c1deca2a);

    // Basic pairing (older firmware): write 4-byte token from pairing advertisement.
    pub const BASIC_PAIR_SERVICE: Uuid = Uuid::from_u128(0x91f1de68_dff6_466e_8b65_ff13b0f16fb8);
    pub const BASIC_TOKEN: Uuid = Uuid::from_u128(0xaba356eb_9633_4e60_b73f_f52516dbd671);

    /// Client name shown by the body.
    pub const IDENTITY: Uuid = Uuid::from_u128(0x85b9163e_62d1_49ff_a6f5_054b4630d4a1);

    pub const CONFIG_SERVICE: Uuid = Uuid::from_u128(0x4c0020fe_f3b6_40de_acc9_77d129067b14);
    /// Indication 1 (AP_STATE): 0x01 = AP up, 0x00 = busy.
    pub const INDICATION_1: Uuid = Uuid::from_u128(0xa68e3f66_0fcc_4395_8d4c_aa980b5877fa);
    pub const INDICATION_2: Uuid = Uuid::from_u128(0xbd17ba04_b76b_4892_a545_b73ba1f74dae);
    pub const NOTIFICATION_1: Uuid = Uuid::from_u128(0xf9150137_5d40_4801_a8dc_f7fc5b01da50);
    pub const GEOTAG_UPDATE: Uuid = Uuid::from_u128(0xad06c7b7_f41a_46f4_a29a_712055319122);
    pub const NOTIFICATION_6: Uuid = Uuid::from_u128(0xe6692c5c_b7cd_44f4_95fc_eda07ce32560);
    pub const NOTIFICATION_3: Uuid = Uuid::from_u128(0x7170fd5a_56d9_4c19_b043_7a7047d8e1a0);

    pub const WIFI_SERVICE: Uuid = Uuid::from_u128(0x4e941240_d01d_46b9_a5ea_67636806830b);
    pub const SSID: Uuid = Uuid::from_u128(0xbf6dc9cf_3606_4ec9_a4c8_d77576e93ea4);
    pub const PASSWORD: Uuid = Uuid::from_u128(0xe809256a_915c_4967_92e8_53b7d4cad213);
    pub const NOTIFICATION_5: Uuid = Uuid::from_u128(0x75823784_fbb7_4b71_abae_cd9a34072e3c);
    pub const NOTIFICATION_7: Uuid = Uuid::from_u128(0xaab609c4_94dd_4d89_bc60_665d5090b828);
    pub const NOTIFICATION_8: Uuid = Uuid::from_u128(0x2a125640_706d_4dd1_b420_c0f4ab93c361);
    pub const NOTIFICATION_9: Uuid = Uuid::from_u128(0x82a9f452_c5ce_4ef5_8203_3fc9a47f8171);
    pub const NOTIFICATION_10: Uuid = Uuid::from_u128(0xdeef7187_3f43_4364_9e22_11a8c8a15951);
    pub const GEOTAG_INTERVAL: Uuid = Uuid::from_u128(0xc95d91ae_b247_4d6d_8661_7dd5d6a0f85b);

    pub const SHUTTER_SERVICE: Uuid = Uuid::from_u128(0x6514eb81_4e8f_458d_aa2a_e691336cdfac);
    /// FUNCTION_LAUNCH_REQUEST: 1 ImportImage, 3 InCameraViewing (used by XApp for imports), 4 RemoteShooting.
    pub const WIFI_WAKE: Uuid = Uuid::from_u128(0x600655e6_3637_42f1_8fb2_44efc5c63b13);
    pub const IMPORT_FUNCTION: [u8; 2] = [0x03, 0x00];

    pub const SECURE_PAIRING_ADVERT: Uuid = Uuid::from_u128(0xa9d2b304_e8d6_4902_8336_352b772d7597);
    pub const RECONNECT_ADVERT: Uuid = Uuid::from_u128(0x804daa8e_ffeb_4ab3_8e75_6edd7303208d);
    pub const LEGACY_ADVERT_1: Uuid = Uuid::from_u128(0xaf854c2e_b214_458e_97e2_912c4ecf2cb8);
    pub const LEGACY_ADVERT_2: Uuid = Uuid::from_u128(0x117c4142_edd4_4c77_8696_dd18eebb770a);

    // Settings backup over BLE.
    pub const STATE_SERVICE: Uuid = Uuid::from_u128(0x4c0020fe_f3b6_40de_acc9_77d129067b14);
    pub const FILE_SERVICE: Uuid = Uuid::from_u128(0xaf854c2e_b214_458e_97e2_912c4ecf2cb8);
    pub const BACKUP_REQUEST: Uuid = Uuid::from_u128(0xf14e7a88_6f57_4872_a69b_b47ef3295c9b);
    pub const BACKUP_STATE: Uuid = Uuid::from_u128(0x11438c83_cfb0_4511_841b_759e0d2321c8);
    pub const FILE_INDEX: Uuid = Uuid::from_u128(0x051dd980_df9d_4472_a2e1_35811dd24ee1);
    pub const FILE_PARTIAL_SIZE: Uuid = Uuid::from_u128(0x7f3400fe_17e7_4b80_8a0e_81b0343c1b49);
    pub const FILE_INFORMATION: Uuid = Uuid::from_u128(0xc922ac69_9480_4348_8f4b_9ee29bc30d1d);
    pub const FILE_PARTIAL_DATA: Uuid = Uuid::from_u128(0xac0c799a_fa6c_4df5_bbc5_bb95cce7e6ea);
    pub const FILE_TRANSACTION_STATE: Uuid =
        Uuid::from_u128(0x2e27ed9f_5506_41cd_ba48_dac06669ad95);
    pub const FILE_TRANSFER_RESULT: Uuid = Uuid::from_u128(0x68052e8a_fb91_404f_8847_0eb4be24308c);

    /// Advertised service UUIDs used for scan filtering.
    pub const ADVERTISED_SERVICES: [Uuid; 5] = [
        Self::RECONNECT_ADVERT,
        Self::SECURE_PAIR_SERVICE,
        Self::SECURE_PAIRING_ADVERT,
        Self::LEGACY_ADVERT_1,
        Self::LEGACY_ADVERT_2,
    ];

    /// Characteristics subscribed to in libfuji order, paired with `is_indication` (important on Android CCCD).
    pub const SUBSCRIPTIONS: [(Uuid, bool); 13] = [
        (Self::INDICATION_1, true),
        (Self::INDICATION_2, true),
        (Self::NOTIFICATION_1, false),
        (Self::GEOTAG_UPDATE, false),
        (Self::NOTIFICATION_3, false),
        (Self::SSID, false),
        (Self::NOTIFICATION_5, false),
        (Self::NOTIFICATION_6, false),
        (Self::NOTIFICATION_7, false),
        (Self::NOTIFICATION_8, false),
        (Self::NOTIFICATION_9, false),
        (Self::NOTIFICATION_10, false),
        (Self::GEOTAG_INTERVAL, false),
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FujiAdvertKind {
    Reconnect,
    SecurePairing,
    BasicPairing,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FujiAdvert {
    pub kind: FujiAdvertKind,
    pub tag: String,
    pub token: Option<Vec<u8>>,
}

impl FujiAdvert {
    /// Parse Fujifilm manufacturer payload (`company_id` 0x04D8 little-endian already included at bytes 0..2,
    /// OR pass `parse_payload` when BlueZ/Android already stripped the 2-byte company ID).
    pub fn parse(manufacturer: &[u8], services: &[Uuid]) -> Option<Self> {
        if manufacturer.len() < 3 {
            return None;
        }
        let company = u16::from_le_bytes([manufacturer[0], manufacturer[1]]);
        if company != FujiBle::COMPANY_ID {
            return None;
        }
        Self::parse_payload(&manufacturer[2..], services)
    }

    /// Parse manufacturer data AFTER the 2-byte company ID `0x04D8` (the format BlueZ & Android return).
    pub fn parse_payload(payload: &[u8], services: &[Uuid]) -> Option<Self> {
        if payload.is_empty() {
            return None;
        }
        let kind_byte = payload[0];
        let rest = &payload[1..];
        if kind_byte == 0x02 && rest.len() >= 4 {
            let token = rest[..4].to_vec();
            let tag = token
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            return Some(Self {
                kind: FujiAdvertKind::BasicPairing,
                tag,
                token: Some(token),
            });
        }
        let text: String = rest
            .iter()
            .copied()
            .filter(|&b| (0x20..0x7f).contains(&b))
            .map(|b| b as char)
            .collect();
        if services.contains(&FujiBle::SECURE_PAIRING_ADVERT) {
            return Some(Self {
                kind: FujiAdvertKind::SecurePairing,
                tag: text,
                token: None,
            });
        }
        if services.contains(&FujiBle::RECONNECT_ADVERT)
            || services.contains(&FujiBle::SECURE_PAIR_SERVICE)
        {
            return Some(Self {
                kind: FujiAdvertKind::Reconnect,
                tag: text,
                token: None,
            });
        }
        Some(Self {
            kind: FujiAdvertKind::Other,
            tag: text,
            token: None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BluetoothPower {
    Unknown,
    On,
    Off,
    Denied,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraWifi {
    pub ssid: String,
    pub password: String,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum GattError {
    #[error("Insufficient encryption or authentication (pairing pending)")]
    PairingPending,
    #[error("Characteristic {0} not found")]
    Missing(Uuid),
    #[error("Bluetooth link dropped: {0}")]
    Disconnected(String),
    #[error("GATT error: {0}")]
    Other(String),
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BleError {
    #[error("Bluetooth is off on this device")]
    Off,
    #[error("Fuji Bridge is not allowed to use Bluetooth")]
    Unauthorized,
    #[error("No Fujifilm camera advertising nearby. Is the camera on?")]
    NotFound,
    #[error("The camera has no characteristic {0}")]
    Missing(Uuid),
    #[error("Timed out {0}")]
    Timeout(String),
    #[error("The camera said it is busy and did not start its Wi-Fi")]
    Busy,
    #[error("Bluetooth link dropped: {0}")]
    Disconnected(String),
    #[error("{0} is paired with another device and did not accept this one. Pair it with this device first.")]
    PairedElsewhere(String),
    #[error(transparent)]
    Gatt(#[from] GattError),
}

#[async_trait]
pub trait GattClient: Send + Sync {
    async fn has(&self, characteristic: Uuid) -> bool;
    async fn read(&self, characteristic: Uuid) -> Result<Vec<u8>, GattError>;
    async fn write(&self, characteristic: Uuid, value: &[u8]) -> Result<(), GattError>;
    async fn subscribe(&self, characteristic: Uuid, indication: bool);
    async fn next_value(&self, characteristic: Uuid, timeout: Duration) -> Option<Vec<u8>>;
}

pub struct FujiWake;

impl FujiWake {
    pub const CLIENT_NAME: &'static str = "Fuji Bridge";

    pub async fn run<G, F>(
        gatt: &G,
        token: Option<&[u8]>,
        mut log: F,
    ) -> Result<CameraWifi, BleError>
    where
        G: GattClient + ?Sized,
        F: FnMut(&str, &str),
    {
        if gatt.has(FujiBle::SECURE_STATUS).await {
            let status = Self::read_through_pairing(
                gatt,
                FujiBle::SECURE_STATUS,
                30,
                Duration::from_secs(2),
                &mut log,
            )
            .await?;
            log("Secure status", &Self::hex(&status));
            if status.len() != 4 {
                return Err(BleError::Missing(FujiBle::SECURE_STATUS));
            }
            let acked = Self::ack(&status);
            gatt.write(FujiBle::SECURE_STATUS, &acked).await?;
        } else if let Some(tok) = token {
            gatt.write(FujiBle::BASIC_TOKEN, tok).await?;
            log("Token sent", &Self::hex(tok));
        }

        gatt.write(FujiBle::IDENTITY, Self::CLIENT_NAME.as_bytes())
            .await?;
        log("Identified", Self::CLIENT_NAME);

        for (uuid, is_indication) in FujiBle::SUBSCRIPTIONS {
            gatt.subscribe(uuid, is_indication).await;
        }

        let mut ssid = Self::text(&gatt.read(FujiBle::SSID).await?);
        log("SSID", &ssid);

        // Drain any stale indication before sending the launch request.
        let _ = gatt.next_value(FujiBle::INDICATION_1, Duration::ZERO).await;
        gatt.write(FujiBle::WIFI_WAKE, &FujiBle::IMPORT_FUNCTION)
            .await?;
        log(
            "Wi-Fi wake sent",
            "03 00 (InCameraViewing, as XApp does for an import)",
        );

        let pre_password = match gatt.read(FujiBle::PASSWORD).await {
            Ok(d) => {
                let p = Self::text(&d);
                log(
                    "Password (pre-AP)",
                    &format!("{} chars ({} raw bytes)", p.len(), d.len()),
                );
                p
            }
            Err(e) => {
                log("Password (pre-AP) read err", &e.to_string());
                String::new()
            }
        };

        let mut busy_answers = 0u32;
        loop {
            let Some(answer) = gatt
                .next_value(FujiBle::INDICATION_1, Duration::from_secs(12))
                .await
            else {
                log("Wi-Fi answer", "none within 12 s, trying anyway");
                break;
            };
            log("Wi-Fi answer", &Self::hex(&answer));
            if answer.first().copied() != Some(0x00) {
                break;
            }
            busy_answers += 1;
            if busy_answers >= 6 {
                return Err(BleError::Busy);
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
            gatt.write(FujiBle::WIFI_WAKE, &FujiBle::IMPORT_FUNCTION)
                .await?;
            log(
                "Wi-Fi wake sent",
                &format!("again after a busy answer ({busy_answers})"),
            );
        }

        // Re-read PASSWORD (and SSID) AFTER AP_STATE indicates the Wi-Fi AP is up:
        // X100VI fw >= 1.31 generates a fresh per-session WPA2 passphrase when launching its AP,
        // so reading before INDICATION_1 can return a stale passphrase and fail 4-way handshake (reason 15).
        let password = match gatt.read(FujiBle::PASSWORD).await {
            Ok(d) => {
                let fresh = Self::text(&d);
                if fresh != pre_password {
                    log(
                        "Password (post-AP)",
                        &format!(
                            "UPDATED ({} -> {} chars, {} raw bytes)",
                            pre_password.len(),
                            fresh.len(),
                            d.len()
                        ),
                    );
                } else {
                    log(
                        "Password (post-AP)",
                        &format!("{} chars ({} raw bytes)", fresh.len(), d.len()),
                    );
                }
                if fresh.is_empty() { pre_password } else { fresh }
            }
            Err(e) => {
                log("Password (post-AP) read err", &e.to_string());
                pre_password
            }
        };
        if let Ok(fresh_ssid_bytes) = gatt.read(FujiBle::SSID).await {
            let fresh_ssid = Self::text(&fresh_ssid_bytes);
            if !fresh_ssid.is_empty() && fresh_ssid != ssid {
                log("SSID (post-AP)", &fresh_ssid);
                ssid = fresh_ssid;
            }
        }

        if ssid.is_empty() {
            return Err(BleError::Missing(FujiBle::SSID));
        }
        Ok(CameraWifi { ssid, password })
    }

    pub async fn read_through_pairing<G, F>(
        gatt: &G,
        characteristic: Uuid,
        attempts: usize,
        pause: Duration,
        log: &mut F,
    ) -> Result<Vec<u8>, GattError>
    where
        G: GattClient + ?Sized,
        F: FnMut(&str, &str),
    {
        let mut attempt = 0usize;
        loop {
            match gatt.read(characteristic).await {
                Ok(data) => return Ok(data),
                Err(GattError::PairingPending) if attempt < attempts => {
                    attempt += 1;
                    if attempt == 1 {
                        log(
                            "Pairing",
                            "Confirm the same six-digit code on this device and on the camera.",
                        );
                    }
                    tokio::time::sleep(pause).await;
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub fn ack(status: &[u8]) -> Vec<u8> {
        let mut out = status.to_vec();
        if out.len() == 4 {
            out[3] = 0x20;
        }
        out
    }

    pub fn text(data: &[u8]) -> String {
        let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
        String::from_utf8_lossy(&data[..end]).trim().to_string()
    }

    pub fn hex(data: &[u8]) -> String {
        data.iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Camera settings backup over BLE (`FujiBackup.swift` port).
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BackupError {
    #[error("This camera does not offer a settings backup over Bluetooth.")]
    Unsupported,
    #[error("The camera is busy. Leave its menus and try again.")]
    Busy,
    #[error("The camera did not answer ({0}).")]
    NoAnswer(String),
    #[error("The camera sent a malformed piece of the backup.")]
    BadChunk,
    #[error("The backup arrived damaged (checksum {got:04X}, expected {expected:04X}).")]
    Checksum { expected: u16, got: u16 },
    #[error("The camera ended the transfer (state {0}).")]
    Ended(u16),
    #[error(transparent)]
    Gatt(#[from] GattError),
}

pub struct FujiBackup;

impl FujiBackup {
    pub async fn run<G, P, L>(
        gatt: &G,
        mut progress: P,
        mut log: L,
    ) -> Result<(String, Vec<u8>), BackupError>
    where
        G: GattClient + ?Sized,
        P: FnMut(usize, usize),
        L: FnMut(&str, &str),
    {
        for needed in [
            FujiBle::BACKUP_REQUEST,
            FujiBle::BACKUP_STATE,
            FujiBle::FILE_PARTIAL_DATA,
            FujiBle::FILE_TRANSACTION_STATE,
        ] {
            if !gatt.has(needed).await {
                return Err(BackupError::Unsupported);
            }
        }
        gatt.subscribe(FujiBle::FILE_TRANSACTION_STATE, false).await;
        gatt.subscribe(FujiBle::BACKUP_STATE, false).await;

        let res = Self::run_inner(gatt, &mut progress, &mut log).await;
        if res.is_err() {
            let _ = gatt.write(FujiBle::FILE_TRANSFER_RESULT, &[0, 0]).await;
        }
        res
    }

    async fn run_inner<G, P, L>(
        gatt: &G,
        progress: &mut P,
        log: &mut L,
    ) -> Result<(String, Vec<u8>), BackupError>
    where
        G: GattClient + ?Sized,
        P: FnMut(usize, usize),
        L: FnMut(&str, &str),
    {
        gatt.write(FujiBle::BACKUP_REQUEST, &[0x01, 0x00]).await?;
        log("Backup requested", "BACKUP_REQUEST = 01 00");
        let ready = gatt
            .next_value(FujiBle::BACKUP_STATE, Duration::from_secs(10))
            .await
            .ok_or_else(|| BackupError::NoAnswer("backup state".into()))?;
        if ready.first().copied() != Some(1) {
            return Err(BackupError::Busy);
        }

        gatt.write(FujiBle::FILE_PARTIAL_SIZE, &[120, 0, 0, 0])
            .await?;
        gatt.write(FujiBle::FILE_INDEX, &[0, 0, 0, 0]).await?;

        let mut data = Vec::new();
        let mut sum: u32 = 0;
        let mut expected: Option<u16> = None;

        loop {
            let state = gatt
                .next_value(FujiBle::FILE_TRANSACTION_STATE, Duration::from_secs(20))
                .await
                .filter(|s| s.len() >= 2)
                .ok_or_else(|| BackupError::NoAnswer("transfer state".into()))?;
            let code = u16::from_le_bytes([state[0], state[1]]);
            match code {
                1 | 2 => {
                    let chunk = gatt.read(FujiBle::FILE_PARTIAL_DATA).await?;
                    let (last, payload) = Self::parse_chunk(&chunk)?;
                    if last {
                        if payload.len() < 2 {
                            return Err(BackupError::BadChunk);
                        }
                        let body = &payload[..payload.len() - 2];
                        let tail = &payload[payload.len() - 2..];
                        data.extend_from_slice(body);
                        sum = sum.wrapping_add(body.iter().map(|&b| b as u32).sum::<u32>());
                        expected = Some(u16::from_le_bytes([tail[0], tail[1]]));
                    } else {
                        data.extend_from_slice(payload);
                        sum = sum.wrapping_add(payload.iter().map(|&b| b as u32).sum::<u32>());
                    }
                    progress(data.len(), 0);
                }
                3 => {
                    let got_sum = (sum & 0xffff) as u16;
                    if let Some(exp) = expected
                        && exp != got_sum
                    {
                        return Err(BackupError::Checksum {
                            expected: exp,
                            got: got_sum,
                        });
                    }
                    let mut name = "backup.dat".to_string();
                    if let Ok(info) = gatt.read(FujiBle::FILE_INFORMATION).await
                        && info.len() >= 44
                    {
                        let raw_name = FujiWake::text(&info[..40]);
                        if !raw_name.is_empty() {
                            name = raw_name;
                        }
                        let size =
                            u32::from_le_bytes([info[40], info[41], info[42], info[43]]) as usize;
                        if size > 0 && size < data.len() {
                            data.truncate(size);
                        }
                    }
                    let _ = gatt.write(FujiBle::FILE_TRANSFER_RESULT, &[3, 0]).await;
                    log(
                        "Backup received",
                        &format!(
                            "{name}, {} bytes, checksum {}.",
                            data.len(),
                            if expected.is_some() { "ok" } else { "absent" }
                        ),
                    );
                    return Ok((name, data));
                }
                other => return Err(BackupError::Ended(other)),
            }
        }
    }

    /// `FILE_PARTIAL_DATA`: `u16 seq, u32 len, [u8; len]`. `seq == 0xFFFF` marks the last chunk.
    pub fn parse_chunk(chunk: &[u8]) -> Result<(bool, &[u8]), BackupError> {
        if chunk.len() < 6 {
            return Err(BackupError::BadChunk);
        }
        let seq = u16::from_le_bytes([chunk[0], chunk[1]]);
        let len = u32::from_le_bytes([chunk[2], chunk[3], chunk[4], chunk[5]]) as usize;
        if 6 + len > chunk.len() {
            return Err(BackupError::BadChunk);
        }
        Ok((seq == 0xffff, &chunk[6..6 + len]))
    }
}
