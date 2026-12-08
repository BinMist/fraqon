//! 界面文案的多语言表。
//!
//! 设计上有两条硬约束：
//!
//! 1. **零分配**：`t()` 直接返回 `&'static str`，表格是编译期常量，渲染热路径
//!    上不碰堆。需要参数的句子（「3 条」「5 分钟前」）走单独的小函数拼 `String`。
//! 2. **回退到中文**：任何没收录的键都回落到简体中文，翻译没跟上也不会出现空字符串。
//!
//! 语言用全局原子量存，切语言时由 app 层调 [`set_lang`]，各视图下次渲染自然读到新值。

use std::sync::atomic::{AtomicU8, Ordering};

use fraqon_config::Lang;

static CURRENT: AtomicU8 = AtomicU8::new(Lang::Zh as u8);

/// 设置当前语言。
pub fn set_lang(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// 当前语言。
pub fn lang() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Ja,
        3 => Lang::ZhHant,
        4 => Lang::Ko,
        5 => Lang::Fr,
        6 => Lang::De,
        7 => Lang::Es,
        _ => Lang::Zh,
    }
}

/// 文案键。列的顺序就是表里列的顺序：简中 / 英 / 日 / 繁中 / 韩 / 法 / 德 / 西。
macro_rules! keys {
    ($($key:ident => [$zh:literal, $en:literal, $ja:literal, $tw:literal, $ko:literal, $fr:literal, $de:literal, $es:literal]),+ $(,)?) => {
        /// 界面文案键。
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Key {
            $($key,)+
        }

        static TABLE: &[[&str; 8]] = &[
            $([$zh, $en, $ja, $tw, $ko, $fr, $de, $es],)+
        ];
    };
}

keys! {
    // —— 托盘菜单 ——
    TrayCapture        => ["截图", "Capture", "キャプチャ", "截圖", "캡처", "Capturer", "Aufnehmen", "Capturar"],
    TrayWindow         => ["截取光标下的窗口", "Window under cursor", "カーソル下のウインドウ", "截取游標下的視窗", "커서 아래 창", "Fenêtre sous le curseur", "Fenster unter dem Cursor", "Ventana bajo el cursor"],
    TrayPreset         => ["预设区域", "Preset area", "プリセット範囲", "預設區域", "지정 영역", "Zone prédéfinie", "Bereich nach Vorgabe", "Área predefinida"],
    TrayRepeat         => ["重复上次区域", "Repeat last area", "前回の範囲を繰り返す", "重複上次區域", "지난 영역 반복", "Répéter la dernière zone", "Letzten Bereich wiederholen", "Repetir última área"],
    TrayScroll         => ["滚动长截图", "Scrolling capture", "スクロール長截図", "捲動長截圖", "스크롤 긴 캡처", "Capture défilante", "Scroll-Aufnahme", "Captura con desplazamiento"],
    TrayMulti          => ["多窗口截图", "Multi-window capture", "複数ウインドウ", "多視窗截圖", "다중 창 캡처", "Fenêtres multiples", "Mehrere Fenster", "Varias ventanas"],
    TrayPinClip        => ["从剪贴板贴图", "Pin from clipboard", "クリップボードからピン", "從剪貼簿貼圖", "클립보드에서 고정", "Épingler depuis le presse-papiers", "Aus Zwischenablage anheften", "Fijar desde portapapeles"],
    TrayDelayFull      => ["延时全屏截图", "Timed full-screen capture", "遅延全画面キャプチャ", "延時全螢幕截圖", "지연 전체 화면 캡처", "Capture plein écran différée", "Verzögerte Vollbildaufnahme", "Captura completa con retardo"],
    TrayFrame          => ["带壳截图", "Window frame capture", "枠付きキャプチャ", "帶殼截圖", "프레임 캡처", "Capture avec cadre", "Mit Rahmen aufnehmen", "Captura con marco"],
    TrayOcr            => ["截图 OCR", "Capture OCR", "キャプチャ OCR", "截圖 OCR", "캡처 OCR", "OCR de capture", "Aufnahme-OCR", "OCR de captura"],
    TrayTranslate      => ["截图翻译", "Capture translate", "キャプチャ翻訳", "截圖翻譯", "캡처 번역", "Traduire la capture", "Aufnahme übersetzen", "Traducir captura"],
    TrayRecord         => ["开始 / 停止 录屏", "Start / stop recording", "録画を開始 / 停止", "開始 / 停止 錄影", "녹화 시작 / 중지", "Démarrer / arrêter l'enregistrement", "Aufnahme starten / stoppen", "Iniciar / detener grabación"],
    TrayRecordArea     => ["录屏（选区）", "Record area", "範囲を録画", "錄影（選區）", "영역 녹화", "Enregistrer une zone", "Bereich aufnehmen", "Grabar un área"],
    TrayAudio          => ["开始 / 停止 录音", "Start / stop audio", "音声を開始 / 停止", "開始 / 停止 錄音", "녹음 시작 / 중지", "Démarrer / arrêter l'audio", "Audio starten / stoppen", "Iniciar / detener audio"],
    TrayClipboard      => ["剪贴板历史", "Clipboard history", "クリップボード履歴", "剪貼簿歷史", "클립보드 기록", "Historique du presse-papiers", "Zwischenablageverlauf", "Historial del portapapeles"],
    TrayPinLib         => ["打开贴图库", "Open pin library", "ピンライブラリを開く", "開啟貼圖庫", "고정 라이브러리 열기", "Ouvrir la bibliothèque d'épingles", "Pin-Bibliothek öffnen", "Abrir biblioteca de fijados"],
    TrayReveal         => ["打开截图文件夹", "Open capture folder", "キャプチャフォルダを開く", "開啟截圖資料夾", "캡처 폴더 열기", "Ouvrir le dossier des captures", "Aufnahmeordner öffnen", "Abrir carpeta de capturas"],
    TrayPrefs          => ["偏好设置…", "Preferences…", "環境設定…", "偏好設定…", "환경 설정…", "Préférences…", "Einstellungen…", "Preferencias…"],
    TrayQuit           => ["退出 Fraqon", "Quit Fraqon", "Fraqon を終了", "結束 Fraqon", "Fraqon 종료", "Quitter Fraqon", "Fraqon beenden", "Salir de Fraqon"],

    // —— 剪贴板面板 ——
    ClipTitle          => ["剪贴板历史", "Clipboard history", "クリップボード履歴", "剪貼簿歷史", "클립보드 기록", "Historique du presse-papiers", "Zwischenablageverlauf", "Historial del portapapeles"],
    ClipClear          => ["清空", "Clear", "消去", "清空", "비우기", "Vider", "Leeren", "Vaciar"],
    ClipEmpty          => ["还没有记录 · 复制的文字和图片会出现在这里", "Nothing yet · copied text and images show up here", "まだ記録なし · コピーした文字と画像がここに出ます", "還沒有紀錄 · 複製的文字和圖片會出現在這裡", "기록 없음 · 복사한 텍스트와 이미지가 여기에 표시됩니다", "Rien pour l'instant · le texte et les images copiés apparaissent ici", "Noch nichts · kopierter Text und Bilder erscheinen hier", "Aún nada · el texto e imágenes copiados aparecen aquí"],
    ClipImage          => ["图片", "Image", "画像", "圖片", "이미지", "Image", "Bild", "Imagen"],
    ClipLink           => ["链接", "Link", "リンク", "連結", "링크", "Lien", "Link", "Enlace"],
    ClipJustNow        => ["刚刚", "just now", "たった今", "剛剛", "방금", "à l'instant", "gerade eben", "ahora mismo"],
    ClipYesterday      => ["昨天", "yesterday", "昨日", "昨天", "어제", "hier", "gestern", "ayer"],

    // —— 录屏后处理 ——
    RecTitle           => ["录屏后处理", "Recording editor", "録画の後処理", "錄影後處理", "녹화 후처리", "Édition de l'enregistrement", "Aufnahme bearbeiten", "Edición de la grabación"],
    RecCompress        => ["压缩", "Compress", "圧縮", "壓縮", "압축", "Compresser", "Komprimieren", "Comprimir"],
    RecHigh            => ["原画", "Max", "最高画質", "原畫", "원본", "Max", "Maximal", "Máxima"],
    RecMedium          => ["均衡", "Balanced", "バランス", "均衡", "균형", "Équilibré", "Ausgeglichen", "Equilibrada"],
    RecLow             => ["最小", "Smallest", "最小", "最小", "최소", "Minimal", "Minimal", "Mínima"],
    RecSkip            => ["跳过", "Skip", "スキップ", "跳過", "건너뛰기", "Ignorer", "Überspringen", "Omitir"],
    RecSave            => ["保存", "Save", "保存", "儲存", "저장", "Enregistrer", "Speichern", "Guardar"],
    RecHint            => ["拖拽画面选裁剪范围 · 回车保存 · Esc 跳过", "Drag to crop · Enter to save · Esc to skip", "ドラッグで範囲指定 · Enter で保存 · Esc でスキップ", "拖曳畫面選裁切範圍 · Enter 儲存 · Esc 跳過", "드래그로 자르기 · Enter 저장 · Esc 건너뛰기", "Glisser pour recadrer · Entrée pour enregistrer · Échap pour ignorer", "Ziehen zum Zuschneiden · Enter speichern · Esc überspringen", "Arrastra para recortar · Intro para guardar · Esc para omitir"],

    // —— 偏好设置页签 ——
    TabGeneral         => ["通用", "General", "一般", "一般", "일반", "Général", "Allgemein", "General"],
    TabCapture         => ["截图", "Capture", "キャプチャ", "截圖", "캡처", "Capture", "Aufnahme", "Captura"],
    TabEffects         => ["效果", "Effects", "効果", "效果", "효과", "Effets", "Effekte", "Efectos"],
    TabOutput          => ["输出", "Output", "出力", "輸出", "출력", "Sortie", "Ausgabe", "Salida"],
    TabAnnotate        => ["标注", "Annotate", "注釈", "標註", "주석", "Annotation", "Anmerkungen", "Anotación"],
    TabPin             => ["贴图", "Pins", "ピン", "貼圖", "고정", "Épingles", "Pins", "Fijados"],
    TabAbout           => ["关于", "About", "概要", "關於", "정보", "À propos", "Über", "Acerca de"],

    // —— 偏好设置：新增的三行 ——
    SetLanguage        => ["界面语言", "Language", "表示言語", "介面語言", "표시 언어", "Langue", "Sprache", "Idioma"],
    SetMaterial        => ["面板毛玻璃材质", "Panel vibrancy", "パネルのすりガラス", "面板毛玻璃材質", "패널 반투명 유리", "Verre dépoli des panneaux", "Milchglas für Panels", "Cristal esmerilado en paneles"],
    SetAutoCollect     => ["自动收录系统截图", "Auto-collect system captures", "システムのキャプチャを自動収集", "自動收錄系統截圖", "시스템 캡처 자동 수집", "Collecter les captures système", "Systemaufnahmen automatisch sammeln", "Recopilar capturas del sistema"],
    SetTheme           => ["外观", "Appearance", "外観", "外觀", "모양", "Apparence", "Erscheinungsbild", "Aspecto"],
    SetThemeAuto       => ["跟随系统", "System", "システムに従う", "跟隨系統", "시스템 설정", "Système", "System", "Sistema"],
    SetThemeLight      => ["浅色", "Light", "ライト", "淺色", "라이트", "Clair", "Hell", "Claro"],
    SetThemeDark       => ["深色", "Dark", "ダーク", "深色", "다크", "Sombre", "Dunkel", "Oscuro"],

    // —— 窗口标题 ——
    WinPrefs           => ["偏好设置", "Preferences", "環境設定", "偏好設定", "환경 설정", "Préférences", "Einstellungen", "Preferencias"],
    PinLibTitle        => ["贴图库", "Pin library", "ピンライブラリ", "貼圖庫", "고정 라이브러리", "Bibliothèque d'épingles", "Pin-Bibliothek", "Biblioteca de fijados"],

    // —— 通用页补充 ——
    SlotPin            => ["贴图剪贴板内容", "Pin clipboard content", "クリップボードをピン", "貼圖剪貼簿內容", "클립보드 고정", "Épingler le presse-papiers", "Zwischenablage anheften", "Fijar portapapeles"],
    SlotPinToggle      => ["隐藏 / 显示全部贴图", "Hide / show all pins", "すべてのピンを隠す / 表示", "隱藏 / 顯示全部貼圖", "모든 고정 숨기기 / 표시", "Masquer / afficher les épingles", "Alle Pins aus-/einblenden", "Ocultar / mostrar fijados"],
    SetLaunch          => ["登录时自动启动", "Launch at login", "ログイン時に起動", "登入時自動啟動", "로그인 시 자동 실행", "Lancer à la connexion", "Bei Anmeldung starten", "Abrir al iniciar sesión"],
    SetCopyAfter       => ["截图后复制到剪贴板", "Copy after capture", "キャプチャ後にコピー", "截圖後複製到剪貼簿", "캡처 후 클립보드 복사", "Copier après la capture", "Nach Aufnahme kopieren", "Copiar tras capturar"],

    // —— 页签标题与说明 ——
    TitleGeneral       => ["通用", "General", "一般", "一般", "일반", "Général", "Allgemein", "General"],
    TitleCapture       => ["截图", "Capture", "キャプチャ", "截圖", "캡처", "Capture", "Aufnahme", "Captura"],
    TitleEffects       => ["效果", "Effects", "効果", "效果", "효과", "Effets", "Effekte", "Efectos"],
    TitleOutput        => ["输出", "Output", "出力", "輸出", "출력", "Sortie", "Ausgabe", "Salida"],
    TitleAnnotate      => ["标注", "Annotate", "注釈", "標註", "주석", "Annotation", "Anmerkungen", "Anotación"],
    TitlePin           => ["贴图", "Pins", "ピン", "貼圖", "고정", "Épingles", "Pins", "Fijados"],
    TitleAbout         => ["关于 Fraqon", "About Fraqon", "Fraqon について", "關於 Fraqon", "Fraqon 정보", "À propos de Fraqon", "Über Fraqon", "Acerca de Fraqon"],
    HintGeneral        => ["外观、快捷键与启动行为", "Appearance, hotkeys and startup", "外観・ショートカット・起動", "外觀、快速鍵與啟動行為", "모양, 단축키 및 시작", "Apparence, raccourcis et démarrage", "Aussehen, Tastenkürzel, Start", "Aspecto, atajos e inicio"],
    HintCapture        => ["框选时取哪些东西、给哪些辅助", "What to grab and which aids to show", "範囲選択時の取得物と補助", "框選時取哪些東西、給哪些輔助", "영역 선택 시 포함할 것과 보조 기능", "Éléments capturés et aides affichées", "Was erfasst wird und welche Hilfen", "Qué capturar y qué ayudas mostrar"],
    HintEffects        => ["成品图的圆角与投影，只作用于保存/复制的那张", "Corner and shadow of the exported image only", "書き出し画像の角丸と影", "成品圖的圓角與陰影，只作用於儲存/複製的那張", "내보낸 이미지의 모서리와 그림자", "Arrondis et ombre de l'image exportée", "Ecken und Schatten nur im Export", "Esquinas y sombra solo al exportar"],
    HintOutput         => ["截图落到哪里、存成什么格式", "Where captures land and in what format", "保存先と形式", "截圖存到哪裡、存成什麼格式", "저장 위치와 형식", "Destination et format", "Speicherort und Format", "Dónde y en qué formato"],
    HintAnnotate       => ["进入标注态后的默认状态", "Defaults once annotation starts", "注釈開始時の初期状態", "進入標註後的預設狀態", "주석 시작 시 기본값", "État par défaut en annotation", "Voreinstellungen beim Anmerken", "Estado inicial al anotar"],
    HintPin            => ["贴图的快捷键与新建时的默认外观", "Pin hotkeys and default look", "ピンのショートカットと既定の見た目", "貼圖的快速鍵與新建預設外觀", "고정 단축키와 기본 모양", "Raccourcis et apparence des épingles", "Tastenkürzel und Standardaussehen", "Atajos y aspecto de los fijados"],
    HintAbout          => ["版本、许可与参考项目", "Version, license and credits", "バージョン・ライセンス・参考", "版本、授權與參考專案", "버전, 라이선스, 참고", "Version, licence et crédits", "Version, Lizenz und Danksagung", "Versión, licencia y créditos"],
}

/// 取一条文案。没有对应翻译时回落到简体中文（表里第 0 列）。
pub fn t(key: Key) -> &'static str {
    let row = &TABLE[key as usize];
    let index = lang() as usize;
    row.get(index).copied().unwrap_or(row[0])
}

/// 「N 条」。
pub fn count(n: usize) -> String {
    match lang() {
        Lang::Zh => format!("{n} 条"),
        Lang::ZhHant => format!("{n} 條"),
        Lang::Ja => format!("{n} 件"),
        Lang::Ko => format!("{n}개"),
        Lang::En => format!("{n} items"),
        Lang::Fr => format!("{n} éléments"),
        Lang::De => format!("{n} Einträge"),
        Lang::Es => format!("{n} elementos"),
    }
}

/// 「3 分钟前 / 2 小时前」。
pub fn minutes_ago(n: i64) -> String {
    match lang() {
        Lang::Zh => format!("{n} 分钟前"),
        Lang::ZhHant => format!("{n} 分鐘前"),
        Lang::Ja => format!("{n} 分前"),
        Lang::Ko => format!("{n}분 전"),
        Lang::En => format!("{n} min ago"),
        Lang::Fr => format!("il y a {n} min"),
        Lang::De => format!("vor {n} Min."),
        Lang::Es => format!("hace {n} min"),
    }
}

/// 「2 小时前」。
pub fn hours_ago(n: i64) -> String {
    match lang() {
        Lang::Zh => format!("{n} 小时前"),
        Lang::ZhHant => format!("{n} 小時前"),
        Lang::Ja => format!("{n} 時間前"),
        Lang::Ko => format!("{n}시간 전"),
        Lang::En => format!("{n} h ago"),
        Lang::Fr => format!("il y a {n} h"),
        Lang::De => format!("vor {n} Std."),
        Lang::Es => format!("hace {n} h"),
    }
}

/// 「图片 · 716 KB」。
pub fn image_size(kb: usize) -> String {
    let tail = if kb >= 1024 {
        format!("{:.1} MB", kb as f64 / 1024.0)
    } else {
        format!("{kb} KB")
    };
    format!("{} · {tail}", t(Key::ClipImage))
}

/// 偏好页「设置行」文案：中文原文 → 英文。设置行数量大、迭代快，做成
/// 一张中文原文到译文的对照表，界面上直接 `tr("中文原文")`。
/// 其余语言暂回落到英文，避免只翻了一半的中英混排。
static ROWS: &[(&str, &str)] = &[
    ("跟随系统时随 macOS 明暗自动切换", "Follows the macOS light and dark setting"),
    ("立即生效", "Applies immediately"),
    ("常驻菜单栏，不弹出任何窗口", "Runs in the menu bar without extra windows"),
    ("TIFF 先行，PNG 随后追加到同一条目", "TIFF first, then PNG appended to the same entry"),
    ("窗口吸附", "Snap to windows"),
    ("光标移到窗口上，自动框住整块窗口", "Frames the whole window under the cursor"),
    ("像素放大镜", "Pixel magnifier"),
    ("10× 放大，光标处显示 #RRGGBB 色值", "10x zoom with a #RRGGBB readout"),
    ("十字辅助线", "Crosshair guides"),
    ("从光标拉出贯穿全屏的细线，对齐边缘用", "Full-screen guide lines for edge alignment"),
    ("截取鼠标指针", "Include the mouse pointer"),
    ("把指针一起截进画面，讲操作步骤时有用", "Captures the pointer, handy for walkthroughs"),
    ("录屏收录系统声音", "Record system audio"),
    ("把应用正在放的声音录进去；和麦克风可同时开", "Captures app audio, may run together with the mic"),
    ("录屏收录麦克风", "Record the microphone"),
    ("用系统默认输入设备录声音，适合边操作边讲解", "Uses the default input device for narration"),
    ("录屏格式", "Video format"),
    ("GIF 只留画面、体积小；MP4 带音轨", "GIF is small and silent; MP4 keeps the audio track"),
    ("录屏帧率", "Frame rate"),
    ("画面越流畅文件越大；GIF 固定 12 fps", "Higher is smoother and larger; GIF stays at 12 fps"),
    ("录屏尺寸", "Video size"),
    ("按选区物理像素缩放，缩一半体积约剩四分之一", "Scales the selection, half size is about a quarter of the data"),
    ("延时截图", "Capture delay"),
    ("按 F1 后等几秒再抓帧，方便展开菜单", "Waits a few seconds after the hotkey so menus can open"),
    ("预设区域尺寸", "Preset area size"),
    ("托盘「预设区域」用这块，统一 4:3", "Used by the tray preset area, all 4:3"),
    ("截图音效", "Capture sound"),
    ("抓帧完成时播一声，确认已经抓到了", "Plays a sound once the frame is captured"),
    ("面板背景改用系统材质，透过窗口能看到桌面", "Panel background uses the system material"),
    ("添加阴影", "Add a shadow"),
    ("成品四周留出透明边，压一层投影", "Leaves a transparent margin with a drop shadow"),
    ("阴影大小", "Shadow size"),
    ("0–40 pt，越大越虚", "0-40 pt, larger is softer"),
    ("阴影颜色", "Shadow color"),
    ("只是背景装饰，不必配得跟主题一致", "Decorative only, need not match the theme"),
    ("增加圆角", "Rounded corners"),
    ("0 pt 就是直角，最多 40 pt", "0 pt is square, up to 40 pt"),
    ("自动保存到文件", "Auto-save to files"),
    ("每张截图都写一份到下面的目录", "Writes every capture into the folder below"),
    ("保存位置", "Save location"),
    ("图片格式", "Image format"),
    ("图片质量", "Image quality"),
    ("仅 JPEG / WebP 生效，PNG 总是无损", "Applies to JPEG and WebP; PNG is always lossless"),
    ("默认工具", "Default tool"),
    ("工具快捷键", "Tool shortcuts"),
    ("贴图剪贴板内容", "Pin clipboard content"),
    ("把剪贴板里的图片贴到光标处", "Pins the clipboard image at the cursor"),
    ("隐藏 / 显示全部贴图", "Hide or show all pins"),
    ("再按一次就全部露出来", "Press again to bring them all back"),
    ("显示贴图窗口按钮", "Show pin window buttons"),
    ("鼠标移入时右上角出现关闭与透明度按钮", "Close and opacity buttons appear on hover"),
    ("双击鼠标左键关闭贴图", "Double-click closes a pin"),
    ("固定在单个桌面上", "Pin to a single desktop"),
    ("只在创建它当时所在的那个桌面出现", "Shows only on the desktop where it was created"),
    ("默认圆角大小", "Default corner radius"),
    ("0–24 pt，只影响之后新建的贴图", "0-24 pt, applies to new pins only"),
    ("默认透明度", "Default opacity"),
    ("0% 完全不透明，最多 80%", "0% is fully opaque, up to 80%"),
    ("贴图默认设置", "Pin defaults"),
    ("Windows · C# · MIT · 功能全集参考", "Windows · C# · MIT · feature reference"),
    ("macOS · Swift · MIT · 交互与面板参考", "macOS · Swift · MIT · interaction reference"),
    ("版本", "Version"),
    ("许可", "License"),
    ("偏好设置", "Preferences"),
    ("修改立即生效，并自动保存到本机配置", "Changes apply immediately and are saved locally"),
    ("桌面与保存目录里新出现的图片自动进剪贴板历史", "New images in the Desktop or save folder land in the clipboard history"),
    ("关闭", "Off"),
    ("黑", "Black"),
    ("灰", "Gray"),
    ("蓝", "Blue"),
    ("3 秒", "3 s"),
    ("5 秒", "5 s"),
    ("10 秒", "10 s"),
    ("版本、许可与参考项目", "Version, license and credits"),
];

/// 把一行中文文案换成当前语言的写法。简体/繁体中文原样返回。
pub fn tr(zh: &'static str) -> &'static str {
    if matches!(lang(), Lang::Zh | Lang::ZhHant) {
        return zh;
    }
    ROWS
        .iter()
        .find(|(zh_text, _)| *zh_text == zh)
        .map(|(_, text)| *text)
        .unwrap_or(zh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_shape_is_consistent() {
        // 表的列数与 `Lang::ALL` 一致，否则切语言会越界。
        assert_eq!(TABLE[0].len(), Lang::ALL.len());
    }

    #[test]
    fn every_locale_has_text() {
        for key in [Key::TrayCapture, Key::ClipTitle, Key::RecSave] {
            for lang in Lang::ALL {
                set_lang(lang);
                assert!(!t(key).is_empty(), "{key:?} 在 {lang:?} 下是空的");
            }
        }
        set_lang(Lang::Zh);
    }

    #[test]
    fn formatting_follows_language() {
        set_lang(Lang::En);
        assert_eq!(count(3), "3 items");
        set_lang(Lang::Zh);
        assert_eq!(count(3), "3 条");
    }
}
