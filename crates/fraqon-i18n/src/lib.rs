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
    TrayCapture       => ["截图", "Capture", "キャプチャ", "截圖", "캡처", "Capturer", "Aufnehmen", "Capturar"],
    TrayWindow        => ["截取光标下的窗口", "Window under cursor", "カーソル下の窓", "截取游標下的視窗", "커서 아래 창", "Fenêtre visée", "Cursor-Fenster", "Ventana cursor"],
    TrayPreset       => ["预设区域", "Preset area", "プリセット範囲", "預設區域", "지정 영역", "Zone prédéfinie", "Vorgabebereich", "Área predefinida"],
    TrayRepeat       => ["重复上次区域", "Repeat last area", "前回の範囲", "重複上次區域", "지난 영역", "Dernière zone", "Letzter Bereich", "Última área"],
    TrayScroll       => ["滚动长截图", "Scrolling capture", "スクロール長截図", "捲動長截圖", "스크롤 긴 캡처", "Défilement", "Scroll-Aufnahme", "Captura larga"],
    TrayMulti       => ["多窗口截图", "Multi-window capture", "複数ウインドウ", "多視窗截圖", "다중 창 캡처", "Multifenêtres", "Mehrere Fenster", "Varias ventanas"],
    TrayPinClip       => ["从剪贴板贴图", "Pin from clipboard", "貼り付けピン", "從剪貼簿貼圖", "클립보드 고정", "Épingler copie", "Bild anheften", "Fijar copia"],
    TrayDelayFull       => ["延时全屏截图", "Timed full-screen capture", "遅延全画面", "延時全螢幕截圖", "지연 전체 화면", "Écran différé", "Später Vollbild", "Pantalla retard"],
    TrayFrame       => ["带壳截图", "Window frame capture", "枠付きキャプチャ", "帶殼截圖", "프레임 캡처", "Avec cadre", "Mit Rahmen", "Con marco"],
    TrayOcr       => ["截图 OCR", "Capture OCR", "キャプチャ OCR", "截圖 OCR", "캡처 OCR", "OCR de capture", "Aufnahme-OCR", "OCR de captura"],
    TrayTranslate       => ["截图翻译", "Capture translate", "キャプチャ翻訳", "截圖翻譯", "캡처 번역", "Traduire", "Übersetzen", "Traducir"],
    TrayRecord       => ["开始 / 停止 录屏", "Start / stop recording", "録画開始/停止", "開始 / 停止 錄影", "녹화 시작/중지", "Vidéo on/off", "Aufnahme-Taste", "Grabar on/off"],
    TrayRecordStop   => ["停止录屏", "Stop recording", "録画を停止", "停止錄影", "녹화 중지", "Arrêter la vidéo", "Aufnahme stoppen", "Detener grabación"],
    TrayRecordArea       => ["录屏（选区）", "Record area", "範囲を録画", "錄影（選區）", "영역 녹화", "Zone à filmer", "Bereich filmen", "Grabar un área"],
    RecordAreaHint       => ["拖动选择录制区域，松手开始录制", "Drag to choose the recording area", "録画範囲をドラッグで選択", "拖曳選擇錄影範圍", "녹화 영역을 드래그", "Glissez pour choisir la zone", "Bereich zum Aufnehmen ziehen", "Arrastra para elegir el área"],
    TrayAudio       => ["开始 / 停止 录音", "Start / stop audio", "録音開始/停止", "開始 / 停止 錄音", "녹음 시작/중지", "Audio on/off", "Audio an/aus", "Audio on/off"],
    TrayClipboard       => ["剪贴板历史", "Clipboard history", "クリップボード", "剪貼簿歷史", "클립보드", "Presse-papiers", "Zwischenablage", "Portapapeles"],
    TrayPinLib       => ["打开贴图库", "Open pin library", "ピン一覧", "開啟貼圖庫", "고정 보관함", "Bibliothèque", "Pin-Bibliothek", "Biblioteca"],
    TrayReveal       => ["打开截图文件夹", "Open capture folder", "キャプチャフォルダを開く", "開啟截圖資料夾", "캡처 폴더 열기", "Ouvrir le dossier des captures", "Aufnahmeordner öffnen", "Abrir carpeta de capturas"],
    TrayPrefs       => ["偏好设置…", "Preferences…", "環境設定…", "偏好設定…", "환경 설정…", "Préférences…", "Einstellungen…", "Preferencias…"],
    TrayQuit       => ["退出 Fraqon", "Quit Fraqon", "Fraqon を終了", "結束 Fraqon", "Fraqon 종료", "Quitter Fraqon", "Fraqon beenden", "Salir de Fraqon"],

    // —— 剪贴板面板 ——
    ClipTitle       => ["剪贴板历史", "Clipboard history", "クリップボード履歴", "剪貼簿歷史", "클립보드 기록", "Historique du presse-papiers", "Zwischenablageverlauf", "Historial del portapapeles"],
    ClipClear       => ["清空", "Clear", "消去", "清空", "비우기", "Vider", "Leeren", "Vaciar"],
    ClipEmpty       => ["还没有记录 · 复制的文字和图片会出现在这里", "Nothing yet · copied text and images show up here", "まだ記録なし · コピーした文字と画像がここに出ます", "還沒有紀錄 · 複製的文字和圖片會出現在這裡", "기록 없음 · 복사한 텍스트와 이미지가 여기에 표시됩니다", "Rien pour l'instant · le texte et les images copiés apparaissent ici", "Noch nichts · kopierter Text und Bilder erscheinen hier", "Aún nada · el texto e imágenes copiados aparecen aquí"],
    ClipImage       => ["图片", "Image", "画像", "圖片", "이미지", "Image", "Bild", "Imagen"],
    ClipLink       => ["链接", "Link", "リンク", "連結", "링크", "Lien", "Link", "Enlace"],
    ClipJustNow       => ["刚刚", "just now", "たった今", "剛剛", "방금", "à l'instant", "gerade eben", "ahora mismo"],
    ClipYesterday       => ["昨天", "yesterday", "昨日", "昨天", "어제", "hier", "gestern", "ayer"],
    ClipSearch          => ["搜索", "Search", "検索", "搜尋", "검색", "Rechercher", "Suchen", "Buscar"],
    ClipNoMatch         => ["没有匹配的条目", "No matching entries", "一致する項目はありません", "沒有符合的項目", "일치하는 항목 없음", "Aucun résultat", "Keine Treffer", "Sin coincidencias"],
    ClipExcludeApp      => ["排除这个应用", "Exclude this app", "このアプリを除外", "排除這個應用", "이 앱 제외", "Exclure cette app", "Diese App ausschließen", "Excluir esta app"],

    RecCompress       => ["压缩", "Compress", "圧縮", "壓縮", "압축", "Compresser", "Komprimieren", "Comprimir"],
    RecHigh       => ["原画", "Max", "最高画質", "原畫", "원본", "Max", "Maximal", "Máxima"],
    RecMedium       => ["均衡", "Balanced", "バランス", "均衡", "균형", "Équilibré", "Ausgeglichen", "Equilibrada"],
    RecLow       => ["最小", "Smallest", "最小", "最小", "최소", "Minimal", "Minimal", "Mínima"],
    RecSkip       => ["保留原片", "Keep original", "元動画を残す", "保留原片", "원본 유지", "Garder l'original", "Original behalten", "Conservar original"],
    RecSave       => ["保存", "Save", "保存", "儲存", "저장", "Enregistrer", "Speichern", "Guardar"],
    RecHint       => ["拖拽画面选裁剪范围 · 回车导出 · Esc 取消并保留原片", "Drag to crop · Enter to export · Esc cancels and keeps the original", "ドラッグで範囲指定 · Enter で書き出し · Esc で取消（元動画は残る）", "拖曳畫面選裁切範圍 · Enter 匯出 · Esc 取消並保留原片", "드래그로 자르기 · Enter 내보내기 · Esc 취소(원본 유지)", "Glisser pour recadrer · Entrée pour exporter · Échap annule et garde l'original", "Ziehen zum Zuschneiden · Enter exportieren · Esc bricht ab, Original bleibt", "Arrastra para recortar · Intro para exportar · Esc cancela y conserva el original"],

    // —— 偏好设置页签 ——
    TabGeneral       => ["通用", "General", "一般", "一般", "일반", "Général", "Allgemein", "General"],
    TabCapture       => ["截图", "Capture", "キャプチャ", "截圖", "캡처", "Capture", "Aufnahme", "Captura"],
    TabEffects       => ["效果", "Effects", "効果", "效果", "효과", "Effets", "Effekte", "Efectos"],
    TabOutput       => ["输出", "Output", "出力", "輸出", "출력", "Sortie", "Ausgabe", "Salida"],
    TabAnnotate       => ["标注", "Annotate", "注釈", "標註", "주석", "Annotation", "Anmerkungen", "Anotación"],
    TabPin       => ["贴图", "Pins", "ピン", "貼圖", "고정", "Épingles", "Pins", "Fijados"],
    TabClipboard => ["剪贴板", "Clipboard", "クリップボード", "剪貼簿", "클립보드", "Presse-papiers", "Zwischenablage", "Portapapeles"],
    SetClipText  => ["记录复制的文字", "Record copied text", "コピーしたテキストを記録", "記錄複製的文字", "복사한 텍스트 기록", "Enregistrer le texte copié", "Kopierten Text speichern", "Registrar texto copiado"],
    SetClipImage => ["记录复制的图片", "Record copied images", "コピーした画像を記録", "記錄複製的圖片", "복사한 이미지 기록", "Enregistrer les images copiées", "Kopierte Bilder speichern", "Registrar imágenes copiadas"],
    SetClipKeep => ["保留时长", "Keep history for", "保存期間", "保留時長", "보관 기간", "Durée de conservation", "Aufbewahrungsdauer", "Tiempo de conservación"],
    SetClipExclude => ["排除的应用", "Excluded apps", "除外するアプリ", "排除的應用", "제외할 앱", "Apps exclues", "Ausgeschlossene Apps", "Apps excluidas"],
    ClipExcludePick => ["选择要排除的应用…", "Choose apps to exclude…", "除外するアプリを選ぶ…", "選擇要排除的應用…", "제외할 앱 선택…", "Choisir les apps à exclure…", "Apps zum Ausschließen wählen…", "Elegir apps a excluir…"],
    ClipExcludeEmpty => ["还没有排除任何应用", "No apps excluded yet", "除外するアプリはまだありません", "尚未排除任何應用", "제외한 앱 없음", "Aucune app exclue", "Noch keine Apps ausgeschlossen", "Ninguna app excluida"],
    TitleClipboard => ["剪贴板历史", "Clipboard history", "クリップボード履歴", "剪貼簿記錄", "클립보드 기록", "Historique du presse-papiers", "Zwischenablage-Verlauf", "Historial del portapapeles"],
    HintClipboard => ["记录复制过的文字与图片，快捷键呼出后可搜索、可回贴", "Keeps copied text and images; press the hotkey to search and paste", "コピーしたテキストと画像を保存。ホットキーで検索・貼り付け", "記錄複製過的文字與圖片，快捷鍵呼出後可搜尋、可回貼", "복사한 텍스트와 이미지를 기록하고 단축키로 검색·붙여넣기", "Garde le texte et les images copiés ; raccourci pour chercher et coller", "Speichert kopierten Text und Bilder; Hotkey zum Suchen und Einfügen", "Guarda texto e imágenes copiados; atajo para buscar y pegar"],
    ClipPickShort => ["选择…", "Choose…", "選択…", "選擇…", "선택…", "Choisir…", "Wählen…", "Elegir…"],
    ClipExcludeTitle => ["排除的应用", "Excluded apps", "除外するアプリ", "排除的應用", "제외할 앱", "Apps exclues", "Ausgeschlossene Apps", "Apps excluidas"],
    TabAbout       => ["关于", "About", "概要", "關於", "정보", "À propos", "Über", "Acerca de"],

    // —— 偏好设置：新增的三行 ——
    SetLanguage       => ["界面语言", "Language", "表示言語", "介面語言", "표시 언어", "Langue", "Sprache", "Idioma"],
    SetMaterial       => ["面板毛玻璃材质", "Panel vibrancy", "パネルのすりガラス", "面板毛玻璃材質", "패널 반투명 유리", "Verre dépoli des panneaux", "Milchglas für Panels", "Cristal esmerilado en paneles"],
    SetAutoCollect       => ["自动收录系统截图", "Auto-collect system captures", "システムのキャプチャを自動収集", "自動收錄系統截圖", "시스템 캡처 자동 수집", "Collecter les captures système", "Systemaufnahmen automatisch sammeln", "Recopilar capturas del sistema"],
    SetDesktopCollect    => ["同时收录桌面截图", "Also watch the Desktop", "デスクトップも収集", "同時收錄桌面截圖", "데스크톱도 수집", "Surveiller aussi le bureau", "Schreibtisch mit erfassen", "Vigilar también el escritorio"],
    SetTheme       => ["外观", "Appearance", "外観", "外觀", "모양", "Apparence", "Erscheinungsbild", "Aspecto"],
    SetThemeAuto       => ["跟随系统", "System", "システムに従う", "跟隨系統", "시스템 설정", "Système", "System", "Sistema"],
    SetThemeLight       => ["浅色", "Light", "ライト", "淺色", "라이트", "Clair", "Hell", "Claro"],
    SetThemeDark       => ["深色", "Dark", "ダーク", "深色", "다크", "Sombre", "Dunkel", "Oscuro"],

    // —— 窗口标题 ——
    WinPrefs       => ["偏好设置", "Preferences", "環境設定", "偏好設定", "환경 설정", "Préférences", "Einstellungen", "Preferencias"],
    TrayShelf         => ["晾衣绳", "Clothesline", "物干しロープ", "晾衣繩", "빨래줄", "Corde à linge", "Wäscheleine", "Tendedero"],
    GuideTitle        => ["权限引导", "Permissions", "権限ガイド", "權限引導", "권한 안내", "Autorisations", "Berechtigungen", "Permisos"],
    GuideEmpty        => ["还没有屏幕录制权限", "Screen recording permission is missing", "画面収録の権限がありません", "還沒有螢幕錄製權限", "화면 기록 권한 없음", "Autorisation d'enregistrement manquante", "Bildschirmaufnahme fehlt", "Falta permiso de grabación"],
    MarketTitle       => ["插件市场", "Plugin market", "プラグインマーケット", "外掛市集", "플러그인 마켓", "Marché d'extensions", "Plugin-Markt", "Mercado de plugins"],
    ConfirmTitle      => ["安装插件", "Install plugin", "プラグインをインストール", "安裝外掛", "플러그인 설치", "Installer l'extension", "Plugin installieren", "Instalar plugin"],
    ConfirmEmpty      => ["确认后才会下载并启用", "Nothing downloaded until you confirm", "確認後にダウンロードします", "確認後才會下載", "확인 후 다운로드", "Rien n'est téléchargé avant confirmation", "Erst nach Bestätigung wird geladen", "No se descarga hasta confirmar"],
    ConfirmInstall    => ["安装", "Install", "インストール", "安裝", "설치", "Installer", "Installieren", "Instalar"],
    UpdateTitle       => ["安装更新", "Install update", "アップデートをインストール", "安裝更新", "업데이트 설치", "Installer la mise à jour", "Update installieren", "Instalar actualización"],
    ConfirmUpgrade    => ["升级", "Upgrade", "アップグレード", "升級", "업그레이드", "Mettre à jour", "Aktualisieren", "Actualizar"],
    ConfirmCancel     => ["取消", "Cancel", "キャンセル", "取消", "취소", "Annuler", "Abbrechen", "Cancelar"],
    UpdateCheckIdle   => ["点右侧按钮检查新版本", "Use the button on the right to check", "右のボタンで確認", "點右側按鈕檢查新版本", "오른쪽 버튼으로 확인", "Utilisez le bouton à droite", "Rechts prüfen", "Usa el botón de la derecha"],
    UpdateChecking    => ["正在检查更新…", "Checking for updates…", "アップデートを確認中…", "正在檢查更新…", "업데이트 확인 중…", "Recherche de mises à jour…", "Suche nach Updates…", "Buscando actualizaciones…"],
    UpdateLatest      => ["已是最新版本", "Up to date", "最新です", "已是最新版本", "최신 버전입니다", "À jour", "Aktuell", "Actualizado"],
    UpdateAvailable   => ["发现新版本", "New version available", "新しいバージョンがあります", "發現新版本", "새 버전 있음", "Nouvelle version disponible", "Neue Version verfügbar", "Nueva versión disponible"],
    UpdateDownloading => ["正在下载", "Downloading", "ダウンロード中", "正在下載", "다운로드 중", "Téléchargement", "Wird geladen", "Descargando"],
    UpdateInstalling  => ["正在安装", "Installing", "インストール中", "正在安裝", "설치 중", "Installation", "Wird installiert", "Instalando"],
    UpdateRestart     => ["完成后自动重启", "restarts automatically", "完了後に再起動", "完成後自動重啟", "완료 후 자동 재시작", "redémarrage automatique", "startet danach neu", "se reinicia al terminar"],
    UpdateSkipped     => ["已跳过", "Skipped", "スキップ済み", "已跳過", "건너뜀", "Ignorée", "Übersprungen", "Omitida"],
    UpdateFailed      => ["检查失败，请稍后重试", "Check failed, try again later", "確認に失敗しました", "檢查失敗，請稍後重試", "확인 실패, 나중에 다시 시도", "Échec, réessayez plus tard", "Fehlgeschlagen, später erneut", "Error, inténtalo más tarde"],
    UpdateCheckNow    => ["立即检查", "Check now", "今すぐ確認", "立即檢查", "지금 확인", "Vérifier", "Jetzt prüfen", "Comprobar"],
    UpdateInstallNow  => ["立即更新", "Update now", "今すぐ更新", "立即更新", "지금 업데이트", "Mettre à jour", "Jetzt aktualisieren", "Actualizar"],
    UpdateSkip        => ["跳过", "Skip", "スキップ", "跳過", "건너뛰기", "Ignorer", "Überspringen", "Omitir"],
    GuideOpenSettings => ["打开系统设置", "Open System Settings", "システム設定を開く", "開啟系統設定", "시스템 설정 열기", "Ouvrir Réglages Système", "Systemeinstellungen öffnen", "Abrir Ajustes del Sistema"],
    GuideRecheck      => ["我已授权，重新检查", "I've granted it, re-check", "許可したので再確認", "已授權，重新檢查", "허용했으니 다시 확인", "Autorisé, revérifier", "Erteilt, erneut prüfen", "Ya lo autoricé, revisar"],
    MarketEmpty       => ["市场里还没有插件 · 索引地址可在配置里改", "No plugins in the market yet", "まだプラグインがありません", "市集裡還沒有外掛", "아직 플러그인 없음", "Aucune extension pour l'instant", "Noch keine Plugins im Markt", "Aún no hay plugins"],
    PaletteTitle      => ["命令面板", "Command palette", "コマンドパレット", "命令面板", "명령 팔레트", "Palette de commandes", "Befehlspalette", "Paleta de comandos"],
    PaletteEmpty      => ["没有匹配的命令 · 插件放在 ~/Library/Application Support/Fraqon/plugins", "No matching command · plugins live in ~/Library/Application Support/Fraqon/plugins", "一致するコマンドなし · プラグインは ~/Library/Application Support/Fraqon/plugins", "沒有相符的命令 · 外掛放在 ~/Library/Application Support/Fraqon/plugins", "일치하는 명령 없음 · 플러그인 경로 ~/Library/Application Support/Fraqon/plugins", "Aucune commande · extensions dans ~/Library/Application Support/Fraqon/plugins", "Kein Befehl · Plugins unter ~/Library/Application Support/Fraqon/plugins", "Sin comandos · plugins en ~/Library/Application Support/Fraqon/plugins"],
    TrayPalette       => ["命令面板", "Command palette", "コマンドパレット", "命令面板", "명령 팔레트", "Palette de commandes", "Befehlspalette", "Paleta de comandos"],
    SearchTitle       => ["搜索 · 截图里的字", "Search · text in captures", "検索 · キャプチャ内の文字", "搜尋 · 截圖裡的文字", "검색 · 캡처 속 글자", "Recherche · texte des captures", "Suche · Text in Aufnahmen", "Buscar · texto en capturas"],
    SearchPlaceholder => ["输入关键词，空格分词", "Type keywords, space-separated", "キーワードを入力（空白区切り）", "輸入關鍵詞，空白分詞", "키워드 입력, 공백 구분", "Mots-clés séparés par des espaces", "Stichwörter, durch Leerzeichen getrennt", "Palabras clave separadas por espacios"],
    SearchEmpty       => ["还没有识别过文字 · OCR 一次就会进索引", "Nothing indexed yet — run OCR once", "まだ文字を認識していません · OCR すると索引に入ります", "還沒有辨識過文字 · OCR 一次就會進索引", "아직 인식한 텍스트 없음 · OCR 한 번이면 색인됩니다", "Aucun texte indexé — lancez un OCR", "Noch kein Text indexiert — einmal OCR ausführen", "Nada indexado — ejecuta un OCR"],
    TraySearch        => ["全局搜索", "Global search", "グローバル検索", "全域搜尋", "전체 검색", "Recherche globale", "Globale Suche", "Búsqueda global"],
    NewNote           => ["新建便签", "New note", "メモを追加", "新增便籤", "새 메모", "Nouveau mémo", "Neue Notiz", "Nueva nota"],
    ShelfTitle        => ["晾衣绳 · 最近截图", "Clothesline · Recent captures", "物干しロープ · 最近の撮影", "晾衣繩 · 最近截圖", "빨래줄 · 최근 캡처", "Corde à linge · Captures récentes", "Wäscheleine · Letzte Aufnahmen", "Tendedero · Capturas recientes"],
    ShelfEmpty        => ["还没有截图 · 截一张就会挂上来", "No captures yet — take one and it hangs here", "まだ撮影がありません · 撮るとここに掛かります", "還沒有截圖 · 截一張就會掛上來", "아직 캡처가 없습니다 · 캡처하면 여기에 걸립니다", "Aucune capture — prenez-en une et elle s'affichera ici", "Noch keine Aufnahmen — eine Aufnahme erscheint hier", "Aún no hay capturas — toma una y aparecerá aquí"],
    ShelfHint         => ["点一下写回剪贴板 · ⌥ 拖成文件 · 空格 Quick Look", "Click to copy · ⌥ drag as file · Space for Quick Look", "クリックでコピー · ⌥ でファイルとしてドラッグ · スペースで Quick Look", "點一下寫回剪貼簿 · ⌥ 拖成檔案 · 空白鍵 Quick Look", "클릭하면 복사 · ⌥ 파일로 드래그 · Space로 Quick Look", "Clic pour copier · ⌥ glisser en fichier · Espace pour Quick Look", "Klick kopiert · ⌥ als Datei ziehen · Leertaste für Quick Look", "Clic para copiar · ⌥ arrastrar como archivo · Espacio para Quick Look"],
    PinLibHint        => ["⌥ 拖出到 Finder · 空格 Quick Look", "⌥ drag to Finder · Space for Quick Look", "⌥ で Finder へドラッグ · スペースで Quick Look", "⌥ 拖到 Finder · 空白鍵 Quick Look", "⌥ Finder로 드래그 · Space로 Quick Look", "⌥ glisser vers Finder · Espace pour Quick Look", "⌥ in Finder ziehen · Leertaste für Quick Look", "⌥ arrastrar a Finder · Espacio para Quick Look"],
    PinLibTitle       => ["贴图库", "Pin library", "ピンライブラリ", "貼圖庫", "고정 라이브러리", "Bibliothèque d'épingles", "Pin-Bibliothek", "Biblioteca de fijados"],
    ShotLibTitle      => ["截图成品库", "Screenshot library", "スクリーンショット履歴", "截圖成品庫", "스크린샷 보관함", "Bibliothèque de captures", "Screenshot-Bibliothek", "Biblioteca de capturas"],
    ShotLibHint       => ["单击用预览打开 · ⌥ 拖出到 Finder · 空格 Quick Look", "Click to open · ⌥ drag out · Space Quick Look", "クリックで開く · ⌥ ドラッグ · スペースでプレビュー", "點擊用預覽開啟 · ⌥ 拖出 · 空白鍵 Quick Look", "클릭해 열기 · ⌥ 끌어내기 · 스페이스 미리보기", "Cliquer pour ouvrir · ⌥ glisser · Espace aperçu", "Klick zum Öffnen · ⌥ ziehen · Leertaste Vorschau", "Clic para abrir · ⌥ arrastrar · Espacio vista rápida"],
    ShotLibEmpty      => ["截图目录里还没有成品", "No screenshots yet", "スクリーンショットがまだありません", "截圖目錄裡還沒有成品", "아직 스크린샷이 없습니다", "Aucune capture pour l'instant", "Noch keine Screenshots", "Aún no hay capturas"],

    // —— 通用页补充 ——
    SlotPin       => ["贴图剪贴板内容", "Pin clipboard content", "貼り付けピン", "貼圖剪貼簿內容", "클립보드 고정", "Épingler copie", "Bild anheften", "Fijar copia"],
    SlotPinToggle       => ["隐藏 / 显示全部贴图", "Hide / show all pins", "全ピン表示切替", "隱藏 / 顯示全部貼圖", "전체 고정 토글", "Pins on/off", "Alle Pins zeigen", "Mostrar fijados"],
    SetLaunch       => ["登录时自动启动", "Launch at login", "ログイン時に起動", "登入時自動啟動", "로그인 시 자동 실행", "Lancer à la connexion", "Bei Anmeldung starten", "Abrir al iniciar sesión"],
    SetCopyAfter       => ["截图后复制到剪贴板", "Copy after capture", "キャプチャ後にコピー", "截圖後複製到剪貼簿", "캡처 후 클립보드 복사", "Copier après la capture", "Nach Aufnahme kopieren", "Copiar tras capturar"],

    // —— 页签标题与说明 ——
    TitleGeneral       => ["通用", "General", "一般", "一般", "일반", "Général", "Allgemein", "General"],
    TitleCapture       => ["截图", "Capture", "キャプチャ", "截圖", "캡처", "Capture", "Aufnahme", "Captura"],
    TitleEffects       => ["效果", "Effects", "効果", "效果", "효과", "Effets", "Effekte", "Efectos"],
    TitleOutput       => ["输出", "Output", "出力", "輸出", "출력", "Sortie", "Ausgabe", "Salida"],
    TitleAnnotate       => ["标注", "Annotate", "注釈", "標註", "주석", "Annotation", "Anmerkungen", "Anotación"],
    TitlePin       => ["贴图", "Pins", "ピン", "貼圖", "고정", "Épingles", "Pins", "Fijados"],
    TitleAbout       => ["关于 Fraqon", "About Fraqon", "Fraqon について", "關於 Fraqon", "Fraqon 정보", "À propos de Fraqon", "Über Fraqon", "Acerca de Fraqon"],
    HintGeneral       => ["外观、快捷键与启动行为", "Appearance, hotkeys and startup", "外観・ショートカット・起動", "外觀、快速鍵與啟動行為", "모양, 단축키 및 시작", "Apparence, raccourcis et démarrage", "Aussehen, Tastenkürzel, Start", "Aspecto, atajos e inicio"],
    HintCapture       => ["框选时取哪些东西、给哪些辅助", "What to grab and which aids to show", "範囲選択時の取得物と補助", "框選時取哪些東西、給哪些輔助", "영역 선택 시 포함할 것과 보조 기능", "Éléments capturés et aides affichées", "Was erfasst wird und welche Hilfen", "Qué capturar y qué ayudas mostrar"],
    HintEffects       => ["成品图的圆角与投影，只作用于保存/复制的那张", "Corner and shadow of the exported image only", "書き出し画像の角丸と影", "成品圖的圓角與陰影，只作用於儲存/複製的那張", "내보낸 이미지의 모서리와 그림자", "Arrondis et ombre de l'image exportée", "Ecken und Schatten nur im Export", "Esquinas y sombra solo al exportar"],
    HintOutput       => ["截图落到哪里、存成什么格式", "Where captures land and in what format", "保存先と形式", "截圖存到哪裡、存成什麼格式", "저장 위치와 형식", "Destination et format", "Speicherort und Format", "Dónde y en qué formato"],
    HintAnnotate       => ["进入标注态后的默认状态", "Defaults once annotation starts", "注釈開始時の初期状態", "進入標註後的預設狀態", "주석 시작 시 기본값", "État par défaut en annotation", "Voreinstellungen beim Anmerken", "Estado inicial al anotar"],
    HintPin       => ["贴图的快捷键与新建时的默认外观", "Pin hotkeys and default look", "ピンのショートカットと既定の見た目", "貼圖的快速鍵與新建預設外觀", "고정 단축키와 기본 모양", "Raccourcis et apparence des épingles", "Tastenkürzel und Standardaussehen", "Atajos y aspecto de los fijados"],
    HintAbout       => ["版本、发布信息与许可", "Version, release info and license", "バージョン・リリース情報・ライセンス", "版本、發佈資訊與授權", "버전, 릴리스 정보, 라이선스", "Version, publication et licence", "Version, Release und Lizenz", "Versión, publicación y licencia"],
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

/// 偏好页「设置行」文案。设置行数量大、迭代快，做成一张中文原文到译文的
/// 对照表，界面上直接 `tr("中文原文")`。
/// 列顺序：英 / 日 / 韩 / 法 / 德 / 西；简繁中文直接返回原文，不必登记。
macro_rules! tr_rows {
    ($($zh:literal => [$en:literal, $ja:literal, $ko:literal, $fr:literal, $de:literal, $es:literal]),+ $(,)?) => {
        static ROWS: &[(&str, [&str; 6])] = &[ $(($zh, [$en, $ja, $ko, $fr, $de, $es])),+ ];
    };
}

tr_rows! {
    "跟随系统时随 macOS 明暗自动切换" => ["Follows the macOS light and dark setting", "macOS のライト/ダークに合わせて切り替え", "macOS 라이트/다크 설정을 따름", "Suit le mode clair/sombre de macOS", "Folgt dem Hell-/Dunkelmodus von macOS", "Sigue el modo claro/oscuro de macOS"],
    "立即生效" => ["Applies immediately", "すぐに反映", "즉시 적용", "Appliqué aussitôt", "Sofort wirksam", "Se aplica al instante"],
    "常驻菜单栏，不弹出任何窗口" => ["Runs in the menu bar without extra windows", "メニューバーに常駐し、ウインドウは開かない", "메뉴 막대에 상주하며 창을 열지 않음", "Reste dans la barre des menus, sans fenêtre", "Bleibt in der Menüleiste, ohne Fenster", "Permanece en la barra de menús, sin ventanas"],
    "TIFF 先行，PNG 随后追加到同一条目" => ["TIFF first, then PNG appended to the same entry", "TIFF を先に、PNG を同じ項目に追記", "TIFF 먼저, PNG를 같은 항목에 추가", "TIFF d'abord, PNG ajouté à la même entrée", "Erst TIFF, PNG folgt im selben Eintrag", "Primero TIFF, luego PNG en la misma entrada"],
    "窗口吸附" => ["Snap to windows", "ウインドウに吸着", "창에 붙이기", "Aligner sur les fenêtres", "An Fenster andocken", "Ajustar a ventanas"],
    "光标移到窗口上，自动框住整块窗口" => ["Frames the whole window under the cursor", "カーソルを合わせるとウインドウ全体を枠取り", "커서를 올리면 창 전체를 선택", "Survole une fenêtre pour la cadrer entièrement", "Cursor auf ein Fenster legt den ganzen Rahmen fest", "Al pasar el cursor se encuadra toda la ventana"],
    "像素放大镜" => ["Pixel magnifier", "ピクセル拡大鏡", "픽셀 돋보기", "Loupe de pixels", "Pixel-Lupe", "Lupa de píxeles"],
    "10× 放大，光标处显示 #RRGGBB 色值" => ["10x zoom with a #RRGGBB readout", "10 倍拡大、カーソル位置に #RRGGBB を表示", "10배 확대, 커서 위치에 #RRGGBB 표시", "Zoom 10× avec code #RRGGBB au curseur", "10-fach, mit #RRGGBB unter dem Cursor", "Zoom 10× con valor #RRGGBB en el cursor"],
    "十字辅助线" => ["Crosshair guides", "十字ガイド", "십자 가이드", "Repères en croix", "Fadenkreuzlinien", "Guías en cruz"],
    "从光标拉出贯穿全屏的细线，对齐边缘用" => ["Full-screen guide lines for edge alignment", "カーソルから全画面に細線を引き、端の位置合わせに", "커서에서 화면 전체로 가는 얇은 선, 가장자리 정렬용", "Lignes fines plein écran depuis le curseur, pour aligner", "Dünne Linien über den Bildschirm zum Ausrichten", "Líneas finas a toda pantalla para alinear bordes"],
    "截取鼠标指针" => ["Include the mouse pointer", "マウスポインタを含める", "마우스 포인터 포함", "Inclure le pointeur", "Mauszeiger mit aufnehmen", "Incluir el puntero"],
    "把指针一起截进画面，讲操作步骤时有用" => ["Captures the pointer, handy for walkthroughs", "ポインタも写し、操作手順の説明に便利", "포인터까지 캡처, 조작 설명에 유용", "Capture aussi le pointeur, utile pour expliquer", "Nimmt den Zeiger mit, praktisch für Anleitungen", "Captura el puntero, útil para explicar pasos"],
    "录屏收录系统声音" => ["Record system audio", "システム音声を録音", "시스템 오디오 녹음", "Enregistrer l'audio système", "Systemton aufnehmen", "Grabar el audio del sistema"],
    "把应用正在放的声音录进去；和麦克风可同时开" => ["Captures app audio, may run together with the mic", "再生中の音を録音、マイクと同時使用可", "앱에서 나는 소리를 녹음, 마이크와 동시 사용 가능", "Capture le son des apps, cumulable avec le micro", "Nimmt App-Ton mit, parallel zum Mikrofon möglich", "Captura el sonido de las apps, junto con el micrófono"],
    "录屏收录麦克风" => ["Record the microphone", "マイクを録音", "마이크 녹음", "Enregistrer le micro", "Mikrofon aufnehmen", "Grabar el micrófono"],
    "用系统默认输入设备录声音，适合边操作边讲解" => ["Uses the default input device for narration", "既定の入力デバイスで録音、操作しながらの解説向け", "기본 입력 장치로 녹음, 조작하며 설명하기 좋음", "Utilise l'entrée par défaut, idéal pour commenter", "Nutzt das Standard-Eingabegerät für Kommentare", "Usa la entrada predeterminada, ideal para narrar"],
    "录屏格式" => ["Video format", "録画形式", "녹화 형식", "Format vidéo", "Aufnahmeformat", "Formato de vídeo"],
    "GIF 只留画面、体积小；MP4 带音轨" => ["GIF is small and silent; MP4 keeps the audio track", "GIF は映像のみで軽量、MP4 は音声付き", "GIF는 화면만, 작음; MP4는 오디오 포함", "GIF léger et muet ; MP4 garde l'audio", "GIF ist klein und stumm; MP4 behält den Ton", "GIF es pequeño y mudo; MP4 conserva el audio"],
    "录屏帧率" => ["Frame rate", "フレームレート", "프레임 레이트", "Cadence", "Bildrate", "Fotogramas por segundo"],
    "画面越流畅文件越大；动图（GIF / APNG / WebP）固定 12 fps" => ["Higher is smoother and larger; GIF / APNG / WebP stay at 12 fps", "高いほど滑らかで大容量、GIF / APNG / WebP は 12 fps 固定", "높을수록 부드럽고 용량 큼, GIF / APNG / WebP는 12fps 고정", "Plus fluide mais plus lourd ; GIF / APNG / WebP restent à 12 fps", "Flüssiger, aber größer; GIF / APNG / WebP bleiben bei 12 fps", "Más fluido y pesado; GIF / APNG / WebP quedan a 12 fps"],
    "录屏尺寸" => ["Video size", "録画サイズ", "녹화 크기", "Taille vidéo", "Aufnahmegröße", "Tamaño de vídeo"],
    "按选区物理像素缩放，缩一半体积约剩四分之一" => ["Scales the selection, half size is about a quarter of the data", "選択範囲の実ピクセルで縮小、半分で容量は約 1/4", "선택 영역 픽셀 기준 축소, 절반이면 용량 약 1/4", "Réduit selon les pixels réels ; moitié = quart du poids", "Skaliert die Auswahl; halbe Größe, etwa ein Viertel der Daten", "Escala los píxeles; a la mitad queda un cuarto"],
    "延时截图" => ["Capture delay", "遅延キャプチャ", "지연 캡처", "Capture différée", "Verzögerte Aufnahme", "Captura con retardo"],
    "按 F1 后等几秒再抓帧，方便展开菜单" => ["Waits a few seconds after the hotkey so menus can open", "F1 の数秒後に撮影、メニューを開くのに便利", "F1 후 몇 초 기다려 캡처, 메뉴 열기 편함", "Attends quelques secondes après F1 pour ouvrir un menu", "Wartet nach F1 einige Sekunden, um Menüs zu öffnen", "Espera unos segundos tras F1 para abrir menús"],
    "预设区域尺寸" => ["Preset area size", "プリセット範囲のサイズ", "지정 영역 크기", "Taille de la zone prédéfinie", "Größe des Vorgabebereichs", "Tamaño del área predefinida"],
    "托盘「预设区域」用这块，统一 4:3" => ["Used by the tray preset area, all 4:3", "メニューバーの「プリセット範囲」で使用、4:3 固定", "메뉴 막대 '지정 영역'에 사용, 4:3 고정", "Utilisé par la zone prédéfinie, toujours 4:3", "Vom Menüleisten-Bereich genutzt, einheitlich 4:3", "Lo usa el área predefinida, siempre 4:3"],
    "截图音效" => ["Capture sound", "キャプチャ効果音", "캡처 소리", "Son de capture", "Aufnahmeton", "Sonido de captura"],
    "抓帧完成时播一声，确认已经抓到了" => ["Plays a sound once the frame is captured", "撮影完了時に鳴らし、取得を確認", "캡처 완료 시 소리를 냄", "Joue un son une fois la capture faite", "Spielt einen Ton, sobald erfasst ist", "Suena al completar la captura"],
    "面板背景改用系统材质，透过窗口能看到桌面" => ["Panel background uses the system material", "パネル背景をシステム素材に、背面のデスクトップが透ける", "패널 배경에 시스템 재질 적용, 뒤 데스크톱이 비침", "Fond des panneaux en matière système, le bureau transparaît", "Panel-Hintergrund als Systemmaterial, Desktop scheint durch", "Fondo con material del sistema, se ve el escritorio"],
    "添加阴影" => ["Add a shadow", "影を付ける", "그림자 추가", "Ajouter une ombre", "Schatten hinzufügen", "Añadir sombra"],
    "成品四周留出透明边，压一层投影" => ["Leaves a transparent margin with a drop shadow", "書き出しの周囲に透明余白と影", "결과물 가장자리에 투명 여백과 그림자", "Marge transparente autour avec une ombre portée", "Transparenter Rand mit Schlagschatten", "Margen transparente con sombra"],
    "阴影大小" => ["Shadow size", "影の大きさ", "그림자 크기", "Taille de l'ombre", "Schattengröße", "Tamaño de la sombra"],
    "0–40 pt，越大越虚" => ["0-40 pt, larger is softer", "0〜40 pt、大きいほどぼやける", "0~40pt, 클수록 흐려짐", "0-40 pt, plus grand est plus flou", "0-40 pt, größer ist weicher", "0-40 pt, mayor es más difusa"],
    "阴影颜色" => ["Shadow color", "影の色", "그림자 색", "Couleur de l'ombre", "Schattenfarbe", "Color de la sombra"],
    "只是背景装饰，不必配得跟主题一致" => ["Decorative only, need not match the theme", "背景装飾のみ、テーマと合わせる必要はない", "배경 장식일 뿐, 테마와 맞출 필요 없음", "Décoratif seulement, sans lien avec le thème", "Nur Dekor, muss nicht zum Theme passen", "Solo decorativo, no debe coincidir con el tema"],
    "增加圆角" => ["Rounded corners", "角丸を付ける", "모서리 둥글게", "Arrondir les angles", "Ecken abrunden", "Redondear esquinas"],
    "0 pt 就是直角，最多 40 pt" => ["0 pt is square, up to 40 pt", "0 pt で直角、最大 40 pt", "0pt면 직각, 최대 40pt", "0 pt = angle droit, jusqu'à 40 pt", "0 pt ist eckig, bis 40 pt", "0 pt es recto, hasta 40 pt"],
    "自动保存到文件" => ["Auto-save to files", "ファイルに自動保存", "파일로 자동 저장", "Enregistrement auto", "Automatisch speichern", "Guardar automáticamente"],
    "每张截图都写一份到下面的目录" => ["Writes every capture into the folder below", "各キャプチャを下のフォルダに保存", "캡처마다 아래 폴더에 저장", "Chaque capture va dans le dossier ci-dessous", "Jede Aufnahme landet im Ordner unten", "Cada captura va a la carpeta de abajo"],
    "保存位置" => ["Save location", "保存先", "저장 위치", "Emplacement", "Speicherort", "Ubicación"],
    "图片格式" => ["Image format", "画像形式", "이미지 형식", "Format d'image", "Bildformat", "Formato de imagen"],
    "图片质量" => ["Image quality", "画質", "이미지 품질", "Qualité d'image", "Bildqualität", "Calidad de imagen"],
    "仅 JPEG 生效，PNG / TIFF / WebP 都是无损" => ["Applies to JPEG only; PNG / TIFF / WebP are lossless", "JPEG のみ有効、PNG / TIFF / WebP は常に可逆", "JPEG에만 적용, PNG / TIFF / WebP는 항상 무손실", "Vaut pour JPEG seulement ; PNG / TIFF / WebP restent sans perte", "Gilt nur für JPEG; PNG / TIFF / WebP bleiben verlustfrei", "Solo JPEG; PNG / TIFF / WebP siempre sin pérdida"],
    "标注文字字体" => ["Annotation font", "注釈のフォント", "주석 글꼴", "Police d'annotation", "Anmerkungs-Schrift", "Fuente de anotación"],
    "只影响文字标注与步骤标题；已有文字保留当时的字体" => ["Applies to text annotations and step titles; existing text keeps its own font", "文字注釈と手順タイトルのみ。既存の文字は作成時のフォントを保つ", "텍스트 주석과 단계 제목에만 적용, 기존 텍스트는 당시 글꼴 유지", "Pour les annotations et titres d'étapes ; le texte existant garde sa police", "Nur Textanmerkungen und Schritt-Titel; bestehender Text behält seine Schrift", "Solo anotaciones y títulos de pasos; el texto existente conserva su fuente"],
    "苹方" => ["PingFang", "ピングファン", "핑팡", "PingFang", "PingFang", "PingFang"],
    "宋体" => ["Songti", "宋体", "송체", "Songti", "Songti", "Songti"],
    "楷体" => ["Kaiti", "楷体", "해서", "Kaiti", "Kaiti", "Kaiti"],
    "圆体" => ["Yuanti", "円体", "둥근체", "Yuanti", "Yuanti", "Yuanti"],
    "默认工具" => ["Default tool", "既定のツール", "기본 도구", "Outil par défaut", "Standardwerkzeug", "Herramienta predeterminada"],
    "工具快捷键" => ["Tool shortcuts", "ツールのショートカット", "도구 단축키", "Raccourcis des outils", "Werkzeug-Tasten", "Atajos de herramientas"],
    "贴图剪贴板内容" => ["Pin clipboard content", "クリップボードをピン", "클립보드 고정", "Épingler le presse-papiers", "Zwischenablage anheften", "Fijar portapapeles"],
    "把剪贴板里的图片贴到光标处" => ["Pins the clipboard image at the cursor", "クリップボードの画像をカーソル位置にピン", "클립보드 이미지를 커서 위치에 고정", "Épingle l'image du presse-papiers au curseur", "Heftet das Bild aus der Zwischenablage am Cursor an", "Fija la imagen del portapapeles en el cursor"],
    "隐藏 / 显示全部贴图" => ["Hide or show all pins", "すべてのピンを隠す / 表示", "모든 고정 숨기기 / 표시", "Masquer / afficher les épingles", "Alle Pins aus-/einblenden", "Ocultar / mostrar los fijados"],
    "再按一次就全部露出来" => ["Press again to bring them all back", "もう一度押すとすべて表示", "다시 누르면 모두 표시", "Une seconde fois les fait réapparaître", "Nochmal drücken zeigt sie wieder", "Otra pulsación los muestra todos"],
    "显示贴图窗口按钮" => ["Show pin window buttons", "ピンのボタンを表示", "고정 창 버튼 표시", "Boutons des épingles", "Pin-Schaltflächen zeigen", "Botones de los fijados"],
    "鼠标移入时右上角出现关闭与透明度按钮" => ["Close and opacity buttons appear on hover", "ホバーで右上に閉じると透明度のボタン", "마우스를 올리면 우측 상단에 닫기/투명도 버튼", "Fermeture et opacité en haut à droite au survol", "Beim Überfahren erscheinen Schließen und Deckkraft", "Al pasar aparecen cerrar y opacidad arriba a la derecha"],
    "双击鼠标左键关闭贴图" => ["Double-click closes a pin", "ダブルクリックでピンを閉じる", "더블클릭하면 고정 창 닫힘", "Double-clic ferme l'épingle", "Doppelklick schließt den Pin", "Doble clic cierra el fijado"],
    "固定在单个桌面上" => ["Pin to a single desktop", "単一デスクトップに固定", "단일 데스크톱에 고정", "Épingler à un seul bureau", "Nur auf einem Desktop anheften", "Fijar a un solo escritorio"],
    "只在创建它当时所在的那个桌面出现" => ["Shows only on the desktop where it was created", "作成時のデスクトップにのみ表示", "만든 당시 데스크톱에서만 표시", "N'apparaît que sur le bureau de création", "Erscheint nur auf dem Erstellungs-Desktop", "Aparece solo en el escritorio de creación"],
    "默认圆角大小" => ["Default corner radius", "既定の角丸", "기본 모서리 반경", "Arrondi par défaut", "Standard-Radius", "Radio predeterminado"],
    "0–24 pt，只影响之后新建的贴图" => ["0-24 pt, applies to new pins only", "0〜24 pt、以後の新しいピンにのみ適用", "0~24pt, 새로 만드는 고정에만 적용", "0-24 pt, pour les nouvelles épingles seulement", "0-24 pt, nur für neue Pins", "0-24 pt, solo para fijados nuevos"],
    "默认透明度" => ["Default opacity", "既定の透明度", "기본 투명도", "Opacité par défaut", "Standard-Deckkraft", "Opacidad predeterminada"],
    "0% 完全不透明，最多 80%" => ["0% is fully opaque, up to 80%", "0% で完全に不透明、最大 80%", "0%는 완전 불투명, 최대 80%", "0 % opaque, jusqu'à 80 %", "0 % ist deckend, bis 80 %", "0 % opaco, hasta 80 %"],
    "贴图默认设置" => ["Pin defaults", "ピンの既定設定", "고정 기본 설정", "Réglages des épingles", "Pin-Standardwerte", "Ajustes de fijados"],
    "Windows · C# · MIT · 功能全集参考" => ["Windows · C# · MIT · feature reference", "Windows · C# · MIT · 機能一覧の参考", "Windows · C# · MIT · 기능 참고", "Windows · C# · MIT · référence fonctionnelle", "Windows · C# · MIT · Funktionsreferenz", "Windows · C# · MIT · referencia de funciones"],
    "macOS · Swift · MIT · 交互与面板参考" => ["macOS · Swift · MIT · interaction reference", "macOS · Swift · MIT · 操作とパネルの参考", "macOS · Swift · MIT · 상호작용 참고", "macOS · Swift · MIT · référence d'interaction", "macOS · Swift · MIT · Interaktionsreferenz", "macOS · Swift · MIT · referencia de interacción"],
    "版本" => ["Version", "バージョン", "버전", "Version", "Version", "Versión"],
    "许可" => ["License", "ライセンス", "라이선스", "Licence", "Lizenz", "Licencia"],
    "检查更新" => ["Check for updates", "アップデートを確認", "업데이트 확인", "Vérifier les mises à jour", "Nach Updates suchen", "Buscar actualizaciones"],
    "立即检查" => ["Check now", "今すぐ確認", "지금 확인", "Vérifier", "Jetzt prüfen", "Comprobar"],
    "偏好设置" => ["Preferences", "環境設定", "환경 설정", "Préférences", "Einstellungen", "Preferencias"],
    "修改立即生效，并自动保存到本机配置" => ["Changes apply immediately and are saved locally", "変更はすぐ反映され、ローカル設定に自動保存", "변경은 즉시 적용되고 로컬 설정에 저장", "Appliqué aussitôt et enregistré localement", "Sofort wirksam und lokal gespeichert", "Se aplica al instante y se guarda localmente"],
    "保存目录里新出现的图片自动进剪贴板历史" => ["New images in the save folder land in the clipboard history", "保存先の新しい画像を履歴に追加", "저장 폴더의 새 이미지를 기록에 추가", "Les nouvelles images du dossier entrent dans l'historique", "Neue Bilder im Speicherort landen im Verlauf", "Las imágenes nuevas de la carpeta van al historial"],
    "同时收录桌面上的新图片；开启时 macOS 会请求一次桌面访问权限" => ["Also collect new images on the Desktop; macOS asks for Desktop access once", "デスクトップの新しい画像も収集。オンにすると macOS が一度だけアクセスを確認", "데스크톱의 새 이미지도 수집하며, 켤 때 macOS가 한 번 권한을 요청", "Collecte aussi les nouvelles images du bureau ; macOS demande l'accès une fois", "Sammelt auch neue Bilder auf dem Schreibtisch; macOS fragt einmal nach Zugriff", "También recoge imágenes nuevas del escritorio; macOS pide acceso una vez"],
    "关闭" => ["Off", "オフ", "끔", "Off", "Off", "Desactivado"],
    "黑" => ["Black", "黒", "검정", "Noir", "Schwarz", "Negro"],
    "灰" => ["Gray", "グレー", "회색", "Gris", "Grau", "Gris"],
    "蓝" => ["Blue", "青", "파랑", "Bleu", "Blau", "Azul"],
    "3 秒" => ["3 s", "3 秒", "3초", "3 s", "3 s", "3 s"],
    "5 秒" => ["5 s", "5 秒", "5초", "5 s", "5 s", "5 s"],
    "10 秒" => ["10 s", "10 秒", "10초", "10 s", "10 s", "10 s"],
    "矩形" => ["Rectangle", "矩形", "사각형", "Rectangle", "Rechteck", "Rectángulo"],
    "椭圆" => ["Ellipse", "楕円", "타원", "Ellipse", "Ellipse", "Elipse"],
    "箭头" => ["Arrow", "矢印", "화살표", "Flèche", "Pfeil", "Flecha"],
    "文字" => ["Text", "テキスト", "텍스트", "Texte", "Text", "Texto"],
    "画笔" => ["Pen", "ペン", "펜", "Crayon", "Stift", "Lápiz"],
    "荧光笔" => ["Highlighter", "マーカー", "형광펜", "Surligneur", "Marker", "Resaltador"],
    "马赛克" => ["Mosaic", "モザイク", "모자이크", "Mosaïque", "Mosaik", "Mosaico"],
    "局部放大" => ["Zoom", "部分拡大", "부분 확대", "Zoom local", "Lupenausschnitt", "Ampliar detalle"],
    "更改…" => ["Change…", "変更…", "변경…", "Modifier…", "Ändern…", "Cambiar…"],
    "恢复默认" => ["Reset", "既定に戻す", "기본값", "Réinitialiser", "Zurücksetzen", "Restablecer"],
    "按键…" => ["Press…", "キー…", "키…", "Touche…", "Taste…", "Tecla…"],
    "撤销" => ["Undo", "元に戻す", "되돌리기", "Annuler", "Rückgängig", "Deshacer"],
    "重做" => ["Redo", "やり直す", "다시 실행", "Rétablir", "Wiederholen", "Rehacer"],
    "贴图" => ["Pin", "ピン", "고정", "Épingler", "Anheften", "Fijar"],
    "完成" => ["Done", "完了", "완료", "Terminé", "Fertig", "Listo"],
    "取消" => ["Cancel", "キャンセル", "취소", "Annuler", "Abbrechen", "Cancelar"],
    "拖出到其他应用" => ["Drag to another app", "他のアプリへドラッグ", "다른 앱으로 끌기", "Glisser vers une app", "In andere App ziehen", "Arrastrar a otra app"],
    "版本、许可与参考项目" => ["Version, license and credits", "バージョン・ライセンス・参考", "버전, 라이선스, 참고", "Version, licence et crédits", "Version, Lizenz und Credits", "Versión, licencia y créditos"],
    "晾衣绳" => ["Shelf", "物干しロープ", "빨래줄", "Fil à linge", "Wäscheleine", "Tendedero"],
    "挂在桌面顶部的那条绳" => ["The rope hanging across the top of your desktop", "デスクトップ上部に吊るしたロープ", "바탕화면 상단에 매단 줄", "Le fil tendu en haut du bureau", "Die Leine oben auf dem Schreibtisch", "El tendedero en la parte superior del escritorio"],
    "放下晾衣绳" => ["Drop the shelf", "ロープを下ろす", "빨래줄 내리기", "Descendre le fil", "Leine herunterlassen", "Bajar el tendedero"],
    "光标贴到菜单栏下沿时自动滑出" => ["Slides out when the pointer touches the menu bar edge", "メニューバー下端に触れると滑り出します", "메뉴 바 아래 가장자리에 닿으면 미끄러져 나옵니다", "Glisse quand le pointeur touche le bas de la barre de menus", "Fährt heraus, wenn der Zeiger die Menüleiste berührt", "Se desliza al tocar el borde de la barra de menús"],
    "指针停在菜单栏时" => ["When the pointer rests at the menu bar", "ポインタがメニューバーにあるとき", "포인터가 메뉴 바에 있을 때", "Quand le pointeur est à la barre de menus", "Wenn der Zeiger an der Menüleiste steht", "Cuando el puntero está en la barra de menús"],
    "只按快捷键" => ["Only via shortcut", "ショートカットのみ", "단축키로만", "Uniquement par raccourci", "Nur per Kurzbefehl", "Solo con atajo"],
    "有新内容挂上时" => ["When something new arrives", "新しい内容が届いたとき", "새 내용이 올라올 때", "Quand du nouveau arrive", "Wenn Neues eintrifft", "Cuando llega algo nuevo"],
    "截了新图或复制了新图片就放下绳" => ["Drop the rope after a new screenshot or copied image", "新しいスクリーンショットやコピー画像でロープを下ろします", "새 캡처나 복사한 이미지가 있으면 줄을 내립니다", "Descend le fil après une capture ou une image copiée", "Leine herunterlassen nach neuem Screenshot oder kopiertem Bild", "Bajar el tendedero tras una captura o imagen copiada"],
    "绳上保留" => ["Keep on the rope", "ロープに残す数", "줄에 남길 개수", "Garder sur le fil", "Auf der Leine behalten", "Conservar en el tendedero"],
    "只挂最近的这么多张，多了自动挤掉最老的" => ["Only the newest ones stay; older cards drop off", "新しいものだけを残し、古いものは外れます", "최신 것만 남고 오래된 것은 빠집니다", "Seules les plus récentes restent, les anciennes tombent", "Nur die neuesten bleiben, ältere fallen ab", "Solo quedan las más recientes; las viejas caen"],
    "大小" => ["Size", "サイズ", "크기", "Taille", "Größe", "Tamaño"],
    "卡片宽度，小 / 中 / 大三档" => ["Card width: small, medium, large", "カード幅：小・中・大", "카드 너비: 작게 / 중간 / 크게", "Largeur des cartes : petit, moyen, grand", "Kartenbreite: klein, mittel, groß", "Ancho de tarjeta: pequeño, mediano, grande"],
    "小" => ["Small", "小", "작게", "Petit", "Klein", "Pequeño"],
    "中" => ["Medium", "中", "중간", "Moyen", "Mittel", "Mediano"],
    "大" => ["Large", "大", "크게", "Grand", "Groß", "Grande"],
}

/// 把一行中文文案换成当前语言的写法。简繁中文原样返回。
pub fn tr(zh: &'static str) -> &'static str {
    if matches!(lang(), Lang::Zh | Lang::ZhHant) {
        return zh;
    }
    let Some((_, cols)) = ROWS.iter().find(|(key, _)| *key == zh) else {
        return zh;
    };
    let index = match lang() {
        Lang::En => 0,
        Lang::Ja => 1,
        Lang::Ko => 2,
        Lang::Fr => 3,
        Lang::De => 4,
        Lang::Es => 5,
        Lang::Zh | Lang::ZhHant => return zh,
    };
    cols[index]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 语言是全局原子量，测试线程并行跑会互相踩；凡是 `set_lang` 的用例都先抢这把锁。
    static LANG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn guard() -> std::sync::MutexGuard<'static, ()> {
        LANG_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn table_shape_is_consistent() {
        // 表的列数与 `Lang::ALL` 一致，否则切语言会越界。
        assert_eq!(TABLE[0].len(), Lang::ALL.len());
    }

    #[test]
    fn every_locale_has_text() {
        let _guard = guard();
        for key in [Key::TrayCapture, Key::ClipTitle, Key::RecSave] {
            for lang in Lang::ALL {
                set_lang(lang);
                assert!(!t(key).is_empty(), "{key:?} 在 {lang:?} 下是空的");
            }
        }
        set_lang(Lang::Zh);
    }

    #[test]
    fn every_row_has_all_six_translations() {
        for (zh, cols) in ROWS {
            for (index, text) in cols.iter().enumerate() {
                assert!(!text.is_empty(), "{zh} 的第 {index} 列是空的");
            }
        }
    }

    #[test]
    fn tr_follows_every_non_chinese_language() {
        let _guard = guard();
        let zh = "像素放大镜";
        for (lang, expect) in [
            (Lang::En, "Pixel magnifier"),
            (Lang::Ja, "ピクセル拡大鏡"),
            (Lang::Ko, "픽셀 돋보기"),
            (Lang::Fr, "Loupe de pixels"),
            (Lang::De, "Pixel-Lupe"),
            (Lang::Es, "Lupa de píxeles"),
        ] {
            set_lang(lang);
            assert_eq!(tr(zh), expect, "{lang:?}");
        }
        set_lang(Lang::ZhHant);
        assert_eq!(tr(zh), zh);
        set_lang(Lang::Zh);
    }

    #[test]
    fn formatting_follows_language() {
        let _guard = guard();
        set_lang(Lang::En);
        assert_eq!(count(3), "3 items");
        set_lang(Lang::Zh);
        assert_eq!(count(3), "3 条");
    }
}
