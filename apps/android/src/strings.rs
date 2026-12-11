//! Tiny EN/ID string table for the Android shell (desktop i18n is a separate
//! binary crate; these ~35 labels stay local on purpose).

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Id,
}

impl Lang {
    pub fn from_code(code: &str) -> Self {
        if code == "id" { Lang::Id } else { Lang::En }
    }
}

pub fn t(lang: Lang, key: &str) -> &'static str {
    match (lang, key) {
        (_, "captions") => match lang {
            Lang::En => "Captions",
            Lang::Id => "Teks",
        },
        (_, "models") => match lang {
            Lang::En => "Models",
            Lang::Id => "Model",
        },
        (_, "history") => match lang {
            Lang::En => "History",
            Lang::Id => "Riwayat",
        },
        (_, "settings") => match lang {
            Lang::En => "Settings",
            Lang::Id => "Pengaturan",
        },
        (_, "start") => match lang {
            Lang::En => "Start",
            Lang::Id => "Mulai",
        },
        (_, "stop") => match lang {
            Lang::En => "Stop",
            Lang::Id => "Berhenti",
        },
        (_, "preparing") => match lang {
            Lang::En => "Waiting for permission…",
            Lang::Id => "Menunggu izin…",
        },
        (_, "recording") => match lang {
            Lang::En => "Recording system audio",
            Lang::Id => "Merekam audio sistem",
        },
        (_, "idle") => match lang {
            Lang::En => "Idle — tap Start, then allow capture",
            Lang::Id => "Siaga — ketuk Mulai, lalu izinkan perekaman",
        },
        (_, "download") => match lang {
            Lang::En => "Download",
            Lang::Id => "Unduh",
        },
        (_, "delete") => match lang {
            Lang::En => "Delete",
            Lang::Id => "Hapus",
        },
        (_, "use") => match lang {
            Lang::En => "Use",
            Lang::Id => "Pakai",
        },
        (_, "installed") => match lang {
            Lang::En => "installed",
            Lang::Id => "terpasang",
        },
        (_, "not_installed") => match lang {
            Lang::En => "not installed",
            Lang::Id => "belum terpasang",
        },
        (_, "current") => match lang {
            Lang::En => "current",
            Lang::Id => "aktif",
        },
        (_, "too_large") => match lang {
            Lang::En => "may not fit this device",
            Lang::Id => "mungkin tidak muat",
        },
        (_, "language") => match lang {
            Lang::En => "Language",
            Lang::Id => "Bahasa",
        },
        (_, "vad") => match lang {
            Lang::En => "Voice activity detection",
            Lang::Id => "Deteksi aktivitas suara",
        },
        (_, "save_transcripts") => match lang {
            Lang::En => "Save transcripts to history",
            Lang::Id => "Simpan transkrip ke riwayat",
        },
        (_, "translation") => match lang {
            Lang::En => "Translate captions (experimental)",
            Lang::Id => "Terjemahkan teks (eksperimental)",
        },
        (_, "diagnostics") => match lang {
            Lang::En => "Diagnostics",
            Lang::Id => "Diagnostik",
        },
        (_, "run_engine_test") => match lang {
            Lang::En => "Run engine test",
            Lang::Id => "Jalankan tes mesin",
        },
        (_, "running") => match lang {
            Lang::En => "Running…",
            Lang::Id => "Berjalan…",
        },
        (_, "no_sessions") => match lang {
            Lang::En => "No saved sessions yet",
            Lang::Id => "Belum ada sesi tersimpan",
        },
        (_, "export") => match lang {
            Lang::En => "Export",
            Lang::Id => "Ekspor",
        },
        (_, "back") => match lang {
            Lang::En => "Back",
            Lang::Id => "Kembali",
        },
        (_, "off") => match lang {
            Lang::En => "Off",
            Lang::Id => "Nonaktif",
        },
        (_, "on") => match lang {
            Lang::En => "On",
            Lang::Id => "Aktif",
        },
        _ => "",
    }
}
