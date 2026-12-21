//! Bilingual EN/ID string table for the Santhra Android app.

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
        // Navigation tabs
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

        // Captions actions & states
        (_, "start") => match lang {
            Lang::En => "Start",
            Lang::Id => "Mulai",
        },
        (_, "start_captions") => match lang {
            Lang::En => "Start captions",
            Lang::Id => "Mulai teks",
        },
        (_, "stop") => match lang {
            Lang::En => "Stop",
            Lang::Id => "Berhenti",
        },
        (_, "preparing") => match lang {
            Lang::En => "Waiting for permission…",
            Lang::Id => "Menunggu izin…",
        },
        (_, "starting") => match lang {
            Lang::En => "Starting…",
            Lang::Id => "Memulai…",
        },
        (_, "stopping") => match lang {
            Lang::En => "Stopping…",
            Lang::Id => "Menghentikan…",
        },
        (_, "recording") => match lang {
            Lang::En => "Live",
            Lang::Id => "Aktif",
        },
        (_, "ready") => match lang {
            Lang::En => "Ready",
            Lang::Id => "Siap",
        },
        (_, "idle") => match lang {
            Lang::En => "Tap Start captions and allow system audio capture to begin.",
            Lang::Id => "Ketuk Mulai teks lalu izinkan perekaman audio sistem untuk memulai.",
        },
        (_, "ready_to_caption") => match lang {
            Lang::En => "Ready to caption",
            Lang::Id => "Siap menampilkan teks",
        },
        (_, "listening_empty") => match lang {
            Lang::En => "Listening to system audio…",
            Lang::Id => "Mendengarkan audio sistem…",
        },
        (_, "listening_hint") => match lang {
            Lang::En => "Play any media or video and live captions will appear here.",
            Lang::Id => "Putar media atau video apa pun dan teks langsung akan muncul di sini.",
        },
        (_, "model_missing_title") => match lang {
            Lang::En => "Speech model not downloaded",
            Lang::Id => "Model suara belum diunduh",
        },
        (_, "model_missing_desc") => match lang {
            Lang::En => "Download a speech recognition model before starting live captions.",
            Lang::Id => {
                "Unduh model pengenalan suara terlebih dahulu sebelum memulai teks langsung."
            }
        },
        (_, "open_models") => match lang {
            Lang::En => "Open Models",
            Lang::Id => "Buka Model",
        },
        (_, "capture_blocked") => match lang {
            Lang::En => "Capture unavailable",
            Lang::Id => "Perekaman tidak tersedia",
        },
        (_, "display_options") => match lang {
            Lang::En => "Display options",
            Lang::Id => "Opsi tampilan",
        },
        (_, "display_options_desc") => match lang {
            Lang::En => "Adjust live caption readability without leaving the stream.",
            Lang::Id => "Sesuaikan keterbacaan teks langsung tanpa keluar dari sesi.",
        },
        (_, "copy") => match lang {
            Lang::En => "Copy",
            Lang::Id => "Salin",
        },
        (_, "copied") => match lang {
            Lang::En => "Copied to clipboard",
            Lang::Id => "Disalin ke papan klip",
        },
        (_, "done") => match lang {
            Lang::En => "Done",
            Lang::Id => "Selesai",
        },

        // Models screen
        (_, "download") => match lang {
            Lang::En => "Download",
            Lang::Id => "Unduh",
        },
        (_, "downloading") => match lang {
            Lang::En => "Downloading",
            Lang::Id => "Mengunduh",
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
            Lang::En => "Installed",
            Lang::Id => "Terpasang",
        },
        (_, "not_installed") => match lang {
            Lang::En => "Not installed",
            Lang::Id => "Belum terpasang",
        },
        (_, "current") => match lang {
            Lang::En => "Active",
            Lang::Id => "Aktif",
        },
        (_, "too_large") => match lang {
            Lang::En => "May not fit",
            Lang::Id => "Mungkin tidak muat",
        },
        (_, "device_memory") => match lang {
            Lang::En => "Device memory",
            Lang::Id => "Memori perangkat",
        },
        (_, "speech_models") => match lang {
            Lang::En => "Speech recognition",
            Lang::Id => "Pengenalan suara",
        },
        (_, "speech_models_desc") => match lang {
            Lang::En => "On-device ASR models filtered by your selected language.",
            Lang::Id => "Model ASR lokal sesuai bahasa yang dipilih.",
        },
        (_, "support_models") => match lang {
            Lang::En => "Voice activity & translation",
            Lang::Id => "Aktivitas suara & terjemahan",
        },
        (_, "support_models_desc") => match lang {
            Lang::En => "Companion models for speech detection and on-device translation.",
            Lang::Id => "Model pendamping untuk deteksi suara dan terjemahan lokal.",
        },
        (_, "model_downloaded") => match lang {
            Lang::En => "Model downloaded",
            Lang::Id => "Model berhasil diunduh",
        },
        (_, "model_deleted") => match lang {
            Lang::En => "Model deleted",
            Lang::Id => "Model dihapus",
        },
        (_, "model_activated") => match lang {
            Lang::En => "Active model updated",
            Lang::Id => "Model aktif diperbarui",
        },
        (_, "confirm_delete_model_title") => match lang {
            Lang::En => "Delete model?",
            Lang::Id => "Hapus model?",
        },
        (_, "confirm_delete_model_desc") => match lang {
            Lang::En => {
                "This removes downloaded model files from device storage. You can download them again anytime."
            }
            Lang::Id => {
                "Berkas model yang diunduh akan dihapus dari penyimpanan perangkat. Anda dapat mengunduhnya lagi kapan saja."
            }
        },

        // History screen
        (_, "search") => match lang {
            Lang::En => "Search",
            Lang::Id => "Cari",
        },
        (_, "search_placeholder") => match lang {
            Lang::En => "Search transcripts or titles…",
            Lang::Id => "Cari transkrip atau judul…",
        },
        (_, "no_sessions") => match lang {
            Lang::En => "No saved sessions yet",
            Lang::Id => "Belum ada sesi tersimpan",
        },
        (_, "no_sessions_desc") => match lang {
            Lang::En => "Saved caption sessions will appear here for review and export.",
            Lang::Id => "Sesi teks yang disimpan akan muncul di sini untuk ditinjau dan diekspor.",
        },
        (_, "no_matches") => match lang {
            Lang::En => "No matching sessions",
            Lang::Id => "Tidak ada sesi yang cocok",
        },
        (_, "no_matches_desc") => match lang {
            Lang::En => "Try a different keyword or clear the search filter.",
            Lang::Id => "Coba kata kunci lain atau hapus filter pencarian.",
        },
        (_, "clear_search") => match lang {
            Lang::En => "Clear search",
            Lang::Id => "Hapus pencarian",
        },
        (_, "export") => match lang {
            Lang::En => "Export",
            Lang::Id => "Ekspor",
        },
        (_, "export_sheet_title") => match lang {
            Lang::En => "Export transcript",
            Lang::Id => "Ekspor transkrip",
        },
        (_, "export_sheet_desc") => match lang {
            Lang::En => "Choose a format to save into app exports.",
            Lang::Id => "Pilih format untuk disimpan ke folder ekspor aplikasi.",
        },
        (_, "fmt_txt_desc") => match lang {
            Lang::En => "Clean plain text without timestamps",
            Lang::Id => "Teks polos bersih tanpa penanda waktu",
        },
        (_, "fmt_md_desc") => match lang {
            Lang::En => "Structured notes with headings and metadata",
            Lang::Id => "Catatan terstruktur dengan judul dan metadata",
        },
        (_, "fmt_json_desc") => match lang {
            Lang::En => "Machine-readable segments and translations",
            Lang::Id => "Data terstruktur segmen dan terjemahan",
        },
        (_, "fmt_srt_desc") => match lang {
            Lang::En => "SubRip subtitle file for video editors",
            Lang::Id => "Berkas takarir SubRip untuk editor video",
        },
        (_, "fmt_vtt_desc") => match lang {
            Lang::En => "WebVTT captions for web and media players",
            Lang::Id => "Teks WebVTT untuk pemutar media dan web",
        },
        (_, "exported_to") => match lang {
            Lang::En => "Transcript exported",
            Lang::Id => "Transkrip berhasil diekspor",
        },
        (_, "session_deleted") => match lang {
            Lang::En => "Session deleted",
            Lang::Id => "Sesi dihapus",
        },
        (_, "confirm_delete_session_title") => match lang {
            Lang::En => "Delete session?",
            Lang::Id => "Hapus sesi?",
        },
        (_, "confirm_delete_session_desc") => match lang {
            Lang::En => {
                "This transcript session and all of its segments will be permanently removed."
            }
            Lang::Id => {
                "Sesi transkrip ini beserta seluruh segmennya akan dihapus secara permanen."
            }
        },
        (_, "segments_empty") => match lang {
            Lang::En => "This session has no recorded caption segments.",
            Lang::Id => "Sesi ini belum memiliki segmen teks terekam.",
        },
        (_, "back") => match lang {
            Lang::En => "Back",
            Lang::Id => "Kembali",
        },
        (_, "cancel") => match lang {
            Lang::En => "Cancel",
            Lang::Id => "Batal",
        },

        // Settings screen
        (_, "appearance") => match lang {
            Lang::En => "Appearance",
            Lang::Id => "Tampilan",
        },
        (_, "theme") => match lang {
            Lang::En => "Theme",
            Lang::Id => "Tema",
        },
        (_, "theme_system") => match lang {
            Lang::En => "System",
            Lang::Id => "Sistem",
        },
        (_, "theme_light") => match lang {
            Lang::En => "Light",
            Lang::Id => "Terang",
        },
        (_, "theme_dark") => match lang {
            Lang::En => "Dark",
            Lang::Id => "Gelap",
        },
        (_, "caption_text_size") => match lang {
            Lang::En => "Caption text size",
            Lang::Id => "Ukuran teks caption",
        },
        (_, "preview_sample") => match lang {
            Lang::En => "Live captions adjust immediately as you speak.",
            Lang::Id => "Teks langsung menyesuaikan seketika saat suara terdeteksi.",
        },
        (_, "show_timestamps") => match lang {
            Lang::En => "Show timestamps",
            Lang::Id => "Tampilkan waktu",
        },
        (_, "show_timestamps_desc") => match lang {
            Lang::En => "Display elapsed time beside each finalized caption line.",
            Lang::Id => "Tampilkan penanda waktu di samping tiap baris teks final.",
        },
        (_, "recognition") => match lang {
            Lang::En => "Language & recognition",
            Lang::Id => "Bahasa & pengenalan",
        },
        (_, "language") => match lang {
            Lang::En => "Language",
            Lang::Id => "Bahasa",
        },
        (_, "lang_en") => "English",
        (_, "lang_id") => "Indonesia",
        (_, "active_model") => match lang {
            Lang::En => "Active model",
            Lang::Id => "Model aktif",
        },
        (_, "manage") => match lang {
            Lang::En => "Manage",
            Lang::Id => "Kelola",
        },
        (_, "vad") => match lang {
            Lang::En => "Voice activity detection",
            Lang::Id => "Deteksi aktivitas suara",
        },
        (_, "vad_desc") => match lang {
            Lang::En => "Skip silent gaps to reduce battery and CPU usage.",
            Lang::Id => "Lewati jeda hening untuk menghemat baterai dan CPU.",
        },
        (_, "save_transcripts") => match lang {
            Lang::En => "Save transcripts to history",
            Lang::Id => "Simpan transkrip ke riwayat",
        },
        (_, "save_transcripts_desc") => match lang {
            Lang::En => "Keep completed sessions in local storage for export.",
            Lang::Id => "Simpan sesi selesai di penyimpanan lokal untuk diekspor.",
        },
        (_, "translation") => match lang {
            Lang::En => "Translate captions",
            Lang::Id => "Terjemahkan teks",
        },
        (_, "translation_desc") => match lang {
            Lang::En => "Experimental on-device translation.",
            Lang::Id => "Terjemahan lokal di perangkat (eksperimental).",
        },
        (_, "target_language") => match lang {
            Lang::En => "Target language",
            Lang::Id => "Bahasa tujuan",
        },
        (_, "translation_pivot_note_title") => match lang {
            Lang::En => "Pivot via English",
            Lang::Id => "Pivot via Bahasa Inggris",
        },
        (_, "translation_pivot_note") => match lang {
            Lang::En => "Translates through English using two models (higher latency and RAM).",
            Lang::Id => {
                "Menerjemahkan lewat Bahasa Inggris dengan dua model (latensi dan RAM lebih tinggi)."
            }
        },
        (_, "translation_same_language") => match lang {
            Lang::En => "Source and target language are the same.",
            Lang::Id => "Bahasa sumber dan bahasa tujuan sama.",
        },
        (_, "translation_missing_hint") => match lang {
            Lang::En => "Download the translation model in Models to enable live translation.",
            Lang::Id => {
                "Unduh model terjemahan di tab Model untuk mengaktifkan terjemahan langsung."
            }
        },
        (_, "diagnostics") => match lang {
            Lang::En => "System & diagnostics",
            Lang::Id => "Sistem & diagnostik",
        },
        (_, "run_engine_test") => match lang {
            Lang::En => "Run engine test",
            Lang::Id => "Jalankan tes mesin",
        },
        (_, "running") => match lang {
            Lang::En => "Running…",
            Lang::Id => "Berjalan…",
        },
        (_, "engine_test_ok") => match lang {
            Lang::En => "Engine test passed",
            Lang::Id => "Tes mesin berhasil",
        },
        (_, "engine_test_failed") => match lang {
            Lang::En => "Engine test failed",
            Lang::Id => "Tes mesin gagal",
        },
        (_, "error") => match lang {
            Lang::En => "Error",
            Lang::Id => "Kesalahan",
        },
        (_, "floating_overlay") => match lang {
            Lang::En => "Floating overlay",
            Lang::Id => "Overlay mengambang",
        },
        (_, "floating_overlay_desc") => match lang {
            Lang::En => "Keep live captions floating above other apps.",
            Lang::Id => "Tampilkan teks langsung mengambang di atas aplikasi lain.",
        },
        (_, "show_overlay") => match lang {
            Lang::En => "Show floating overlay",
            Lang::Id => "Tampilkan overlay",
        },
        (_, "hide_overlay") => match lang {
            Lang::En => "Hide floating overlay",
            Lang::Id => "Sembunyikan overlay",
        },
        (_, "overlay_permission_title") => match lang {
            Lang::En => "Overlay permission required",
            Lang::Id => "Izin overlay diperlukan",
        },
        (_, "overlay_permission_desc") => match lang {
            Lang::En => {
                "Allow Santhra to display over other apps so captions stay visible while watching videos."
            }
            Lang::Id => {
                "Izinkan Santhra tampil di atas aplikasi lain agar teks tetap terlihat saat menonton video."
            }
        },
        (_, "grant_permission") => match lang {
            Lang::En => "Grant permission",
            Lang::Id => "Beri izin",
        },
        (_, "overlay_permission_granted") => match lang {
            Lang::En => "Overlay permission granted",
            Lang::Id => "Izin overlay diberikan",
        },
        (_, "overlay_auto_show") => match lang {
            Lang::En => "Auto-show when recording",
            Lang::Id => "Otomatis tampil saat merekam",
        },
        (_, "overlay_auto_show_desc") => match lang {
            Lang::En => "Open the floating caption pop-up automatically whenever a session starts.",
            Lang::Id => "Buka pop-up teks mengambang secara otomatis saat sesi dimulai.",
        },
        (_, "overlay_touch_through") => match lang {
            Lang::En => "Touch-through mode",
            Lang::Id => "Mode tembus sentuhan",
        },
        (_, "overlay_touch_through_desc") => match lang {
            Lang::En => "Lock overlay position and pass taps through to apps underneath.",
            Lang::Id => "Kunci posisi overlay dan teruskan sentuhan ke aplikasi di bawahnya.",
        },
        (_, "overlay_opacity") => match lang {
            Lang::En => "Background opacity",
            Lang::Id => "Opasitas latar",
        },
        (_, "overlay_style") => match lang {
            Lang::En => "Overlay style",
            Lang::Id => "Gaya overlay",
        },
        (_, "overlay_style_card") => match lang {
            Lang::En => "Card",
            Lang::Id => "Kartu",
        },
        (_, "overlay_style_highlight") => match lang {
            Lang::En => "Text highlight",
            Lang::Id => "Sorot teks",
        },
        (_, "overlay_highlight_color") => match lang {
            Lang::En => "Highlight colour",
            Lang::Id => "Warna sorotan",
        },
        (_, "overlay_lines") => match lang {
            Lang::En => "Max overlay lines",
            Lang::Id => "Maksimal baris overlay",
        },
        (_, "overlay_waiting_captions") => match lang {
            Lang::En => "Listening for captions…",
            Lang::Id => "Menunggu teks…",
        },
        (_, "overlay_shown") => match lang {
            Lang::En => "Floating overlay enabled",
            Lang::Id => "Overlay mengambang aktif",
        },
        (_, "overlay_hidden") => match lang {
            Lang::En => "Floating overlay hidden",
            Lang::Id => "Overlay mengambang ditutup",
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
