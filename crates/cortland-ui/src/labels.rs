//! Fixed interface text only. Never translate user input, catalog metadata or persisted IDs.
use crate::metadata::METADATA;
use cortland_core::LibrarySection;

#[derive(Clone, Copy)]
pub struct Label([&'static str; 7]);

impl Label {
    pub fn text(self) -> &'static str {
        self.0[METADATA.language_index()]
    }

    pub(crate) fn with_pair(self, first: &str, second: &str) -> String {
        // Interpolate only template slots. Playlist names can themselves contain braces.
        let (before, after) = self.text().split_once("{}").expect("missing label slot");
        format!("{before}{first}{}", after.replacen("{}", second, 1))
    }

    pub(crate) fn with(self, value: &str) -> String {
        self.text().replace("{}", value)
    }
}

pub(crate) fn library_title(section: LibrarySection) -> &'static str {
    match section {
        LibrarySection::RecentlyAdded => RECENT,
        LibrarySection::Artists => ARTISTS,
        LibrarySection::Albums => ALBUMS,
        LibrarySection::Songs => SONGS,
    }
    .text()
}

// Each row requires English, French, German, Spanish, Japanese, Simplified and Traditional Chinese.
macro_rules! translations {
    ($($name:ident: [$($text:literal),+];)+) => {
        $(pub const $name: Label = Label([$($text),+]);)+

        #[test]
        fn every_translation_preserves_its_placeholders() {
            $(for text in $name.0 {
                assert!(!text.is_empty());
                assert_eq!(text.matches("{}").count(), $name.0[0].matches("{}").count());
            })+
        }
    };
}

pub(crate) mod dialogs;
pub(crate) mod preferences;
pub mod sign_in;

translations! {
    ART_CLEARED: ["Cached images cleared · {}", "Images en cache effacées · {}", "Bilder aus Cache entfernt · {}", "Imágenes eliminadas de la caché · {}", "消去したキャッシュ画像 · {}", "已清除缓存图片 · {}", "已清除快取圖片 · {}"];
    CONNECTED: ["Connected", "Connecté", "Verbunden", "Conectado", "接続済み", "已连接", "已連接"];
    DEMO_MODE: ["Demo mode", "Mode démo", "Demomodus", "Modo demo", "デモモード", "演示模式", "示範模式"];
    LOCAL_CATALOG: ["Local catalog", "Catalogue local", "Lokaler Katalog", "Catálogo local", "ローカルカタログ", "本地目录", "本機目錄"];
    DEMO_RESET: ["Demo settings reset when you quit", "Les réglages de démo sont réinitialisés à la fermeture", "Demo-Einstellungen werden beim Beenden zurückgesetzt", "Los ajustes de la demo se restablecen al salir", "終了時にデモ設定がリセットされます", "退出时重置演示设置", "結束時重置示範設定"];
    AUDIO_CACHE: ["Audio cache size", "Taille du cache audio", "Audiocache-Größe", "Tamaño de caché de audio", "オーディオキャッシュのサイズ", "音频缓存大小", "音訊快取大小"];
    AUDIO_CACHE_HELP: ["Streaming uses a playback buffer. There is no configurable offline audio cache.", "La lecture en streaming utilise une mémoire tampon. Le cache audio hors ligne n’est pas configurable.", "Streaming nutzt einen Wiedergabepuffer. Es gibt keinen einstellbaren Offline-Audiocache.", "La reproducción en línea usa un búfer. No hay caché de audio sin conexión configurable.", "ストリーミングは再生バッファを使用します。オフライン用のキャッシュは設定できません。", "流媒体使用播放缓冲区。无法配置离线音频缓存。", "串流使用播放緩衝區。無法設定離線音訊快取。"];
    ART_CACHE: ["Artwork cache", "Cache des illustrations", "Bildcache", "Caché de imágenes", "アートワークキャッシュ", "插图缓存", "插圖快取"];
    ART_CACHE_HELP: ["Clear cached album covers and artist portraits from memory.", "Effacez de la mémoire les pochettes et photos d’artistes en cache.", "Albumcover und Künstlerbilder aus dem Arbeitsspeicher entfernen.", "Elimina de la memoria las portadas y fotos de artistas en caché.", "メモリ内のアルバムカバーとアーティスト写真を消去します。", "从内存中清除缓存的专辑封面和艺人照片。", "從記憶體清除快取的專輯封面和藝人相片。"];
    CLEAR_CACHE: ["Clear cache", "Vider le cache", "Cache leeren", "Vaciar caché", "キャッシュを消去", "清除缓存", "清除快取"];
    SHORT_LOCAL: ["Local", "Local", "Lokal", "Local", "ローカル", "本地", "本機"];
    RESET_SETTINGS: ["Reset all settings", "Réinitialiser tous les réglages", "Alle Einstellungen zurücksetzen", "Restablecer todos los ajustes", "すべての設定をリセット", "重置所有设置", "重置所有設定"];
    RESET_HELP: ["Restore every Cortland preference across all categories to defaults.", "Rétablissez les valeurs par défaut de tous les réglages de Cortland.", "Alle Einstellungen von Cortland auf die Standardwerte zurücksetzen.", "Restaura los valores predeterminados de todas las preferencias de Cortland.", "Cortlandのすべての設定をデフォルトに戻します。", "将 Cortland 的所有设置恢复为默认值。", "將 Cortland 的所有設定還原為預設值。"];
    RESET_ALL: ["Reset all", "Tout réinitialiser", "Alles zurücksetzen", "Restablecer todo", "すべてリセット", "全部重置", "全部重置"];
    ABOUT_APP: ["About Cortland", "À propos de Cortland", "Über Cortland", "Acerca de Cortland", "Cortlandについて", "关于 Cortland", "關於 Cortland"];
    ABOUT_HELP: ["Atmospheric Liquid Glass Apple Music client.", "Client Apple Music au style Atmospheric Liquid Glass.", "Apple Music-Client im Stil von Atmospheric Liquid Glass.", "Cliente de Apple Music con diseño Atmospheric Liquid Glass.", "Atmospheric Liquid GlassデザインのApple Musicクライアントです。", "采用 Atmospheric Liquid Glass 设计的 Apple Music 客户端。", "採用 Atmospheric Liquid Glass 設計的 Apple Music 用戶端。"];
    UNAVAILABLE: ["Unavailable", "Indisponible", "Nicht verfügbar", "No disponible", "利用不可", "不可用", "無法使用"];
    LIB_TITLE: ["Title", "Titre", "Titel", "Título", "タイトル", "标题", "標題"];
    AUTO_FAVORITES: ["Automatically add favorites to Library", "Ajouter les favoris à la bibliothèque", "Favoriten automatisch zur Mediathek hinzufügen", "Añadir favoritos a la biblioteca", "お気に入りをライブラリに自動追加", "自动将收藏加入资料库", "自動將喜愛項目加入資料庫"];
    AUTO_FAVORITES_HELP: ["Save songs to your library when you favorite them.", "Ajoutez les morceaux à la bibliothèque en les marquant comme favoris.", "Beim Favorisieren werden Titel in der Mediathek gesichert.", "Guarda las canciones en la biblioteca al marcarlas como favoritas.", "お気に入りにした曲をライブラリに保存します。", "收藏歌曲时将其存入资料库。", "將歌曲標為喜愛時存入資料庫。"];
    SORT_DEFAULT: ["Default library sort", "Tri de la bibliothèque par défaut", "Standardsortierung der Mediathek", "Orden predeterminado de la biblioteca", "ライブラリのデフォルトの並び順", "资料库默认排序", "資料庫預設排序"];
    SORT_DEFAULT_HELP: ["Ordering applied when opening Albums, Artists, or Songs.", "Ordre utilisé pour les albums, les artistes et les morceaux.", "Reihenfolge beim Öffnen von Alben, Künstlern und Titeln.", "Orden al abrir álbumes, artistas o canciones.", "アルバム、アーティスト、曲を開いたときの並び順です。", "打开专辑、艺人或歌曲时使用的顺序。", "打開專輯、藝人或歌曲時採用的順序。"];
    COMPILATIONS: ["Group compilations", "Regrouper les compilations", "Compilations gruppieren", "Agrupar recopilatorios", "コンピレーションをまとめる", "合并显示合辑", "合併顯示合輯"];
    COMPILATIONS_HELP: ["When sorting albums by artist, file compilations together under Various Artists.", "Lors du tri par artiste, regroupez les compilations sous « Divers artistes ».", "Bei Sortierung nach Künstler erscheinen Compilations unter „Verschiedene Künstler“.", "Al ordenar por artista, agrupa los recopilatorios en Varios artistas.", "アーティスト順のとき、コンピレーションを「ヴァリアス・アーティスト」にまとめます。", "按艺人排序时，将合辑归到“群星”下。", "依藝人排序時，將合輯歸入「群星」。"];
    ARTICLES: ["Ignore leading \"The\" / \"A\" when sorting", "Ignorer « The » et « A » en début de titre", "„The“ und „A“ am Anfang ignorieren", "Ignorar «The» y «A» al ordenar", "先頭の「The」「A」を無視", "排序时忽略开头的“The”和“A”", "排序時忽略開頭的「The」和「A」"];
    ARTICLES_HELP: ["Sort titles and artists without leading English articles.", "Ignorez les articles anglais au début des titres et noms d’artiste.", "Titel und Künstler ohne vorangestellte englische Artikel sortieren.", "Ordena títulos y artistas sin los artículos iniciales en inglés.", "タイトルとアーティスト名の先頭にある英語の冠詞を除いて並べ替えます。", "按标题和艺人排序时忽略开头的英语冠词。", "依標題和藝人排序時忽略開頭的英文冠詞。"];
    SEARCH_SCOPE: ["Default search scope", "Priorité de recherche", "Suchpriorität", "Prioridad de búsqueda", "検索の優先範囲", "默认搜索范围", "預設搜尋範圍"];
    SEARCH_SCOPE_HELP: ["Choose whether global search prioritizes Apple Music or your library.", "Donnez la priorité à Apple Music ou à votre bibliothèque dans les résultats.", "Apple Music oder die Mediathek bei der Suche bevorzugen.", "Elige si se da prioridad a Apple Music o a tu biblioteca.", "検索時にApple Musicとライブラリのどちらを優先するか選びます。", "选择搜索时优先显示 Apple Music 还是资料库中的结果。", "選擇搜尋時優先顯示 Apple Music 或資料庫中的結果。"];
    YOUR_LIBRARY: ["Your Library", "Bibliothèque", "Mediathek", "Tu biblioteca", "ライブラリ", "你的资料库", "你的資料庫"];
    PRIVACY_INTEGRATIONS: ["Integrations & Privacy", "Intégrations et confidentialité", "Integrationen und Datenschutz", "Integraciones y privacidad", "外部連携とプライバシー", "集成与隐私", "整合與隱私權"];
    DISCORD_HELP: ["Share your song and artist through the Discord desktop app for this session.", "Partagez le morceau et l’artiste dans Discord sur ordinateur pour cette session.", "Titel und Künstler für diese Sitzung über die Discord-Desktop-App teilen.", "Comparte la canción y el artista en la app de Discord para ordenador durante esta sesión.", "このセッション中、デスクトップ版Discordで曲とアーティストを共有します。", "仅在本次会话中通过 Discord 桌面应用分享歌曲和艺人。", "僅在本次工作階段透過 Discord 桌面版分享歌曲和藝人。"];
    DISCORD_SETUP: ["Set CORTLAND_DISCORD_APP_ID and launch with a connected player.", "Définissez CORTLAND_DISCORD_APP_ID et démarrez avec un lecteur connecté.", "CORTLAND_DISCORD_APP_ID festlegen und mit verbundenem Player starten.", "Define CORTLAND_DISCORD_APP_ID e inicia con un reproductor conectado.", "CORTLAND_DISCORD_APP_ID を設定し、プレーヤーを接続して起動してください。", "设置 CORTLAND_DISCORD_APP_ID 并在连接播放器后启动。", "設定 CORTLAND_DISCORD_APP_ID 並在連接播放器後啟動。"];
    HIDE_PAUSED: ["Hide paused songs", "Masquer les morceaux en pause", "Pausierte Titel ausblenden", "Ocultar canciones en pausa", "一時停止中の曲を非表示", "隐藏已暂停的歌曲", "隱藏已暫停的歌曲"];
    HIDE_PAUSED_HELP: ["Clear Discord status when playback pauses.", "Effacez le statut Discord pendant la pause.", "Discord-Status beim Pausieren löschen.", "Borra el estado de Discord al pausar.", "一時停止時にDiscordのステータスを消去します。", "暂停播放时清除 Discord 状态。", "暫停播放時清除 Discord 狀態。"];
    LISTENS: ["ListenBrainz scrobbling", "Envoi à ListenBrainz", "ListenBrainz-Scrobbling", "Envío a ListenBrainz", "ListenBrainzへの送信", "提交到 ListenBrainz", "傳送至 ListenBrainz"];
    LISTENS_HELP: ["Send qualifying listens to ListenBrainz for this session. Your listens may be public.", "Envoyez les écoutes admissibles de cette session à ListenBrainz. Elles peuvent être publiques.", "Geeignete Wiedergaben dieser Sitzung an ListenBrainz senden. Sie können öffentlich sein.", "Envía las escuchas válidas de esta sesión a ListenBrainz. Pueden ser públicas.", "このセッションの対象となる再生履歴をListenBrainzに送信します。履歴が公開される場合があります。", "将本次会话中符合条件的播放记录发送到 ListenBrainz。记录可能公开。", "將本次工作階段中符合條件的播放記錄傳送至 ListenBrainz。記錄可能公開。"];
    LISTENS_SETUP: ["Set CORTLAND_LISTENBRAINZ_TOKEN_FILE to a private token file and launch with a connected player.", "Définissez CORTLAND_LISTENBRAINZ_TOKEN_FILE sur un fichier de jeton privé et démarrez avec un lecteur connecté.", "CORTLAND_LISTENBRAINZ_TOKEN_FILE auf eine private Tokendatei setzen und mit verbundenem Player starten.", "Configura CORTLAND_LISTENBRAINZ_TOKEN_FILE con un archivo de token privado e inicia con el reproductor conectado.", "CORTLAND_LISTENBRAINZ_TOKEN_FILE に非公開のトークンファイルを指定し、プレーヤーを接続して起動してください。", "将 CORTLAND_LISTENBRAINZ_TOKEN_FILE 指向私密令牌文件，连接播放器后启动。", "將 CORTLAND_LISTENBRAINZ_TOKEN_FILE 指向私人權杖檔案，連接播放器後啟動。"];
    SAVE_HISTORY: ["Save listening history", "Enregistrer l’historique d’écoute", "Hörverlauf speichern", "Guardar historial de escucha", "再生履歴を保存", "保存播放历史", "儲存播放記錄"];
    SAVE_HISTORY_HELP: ["Keep up to 200 recent plays in this profile. Turning this off stops new entries.", "Conservez jusqu’à 200 écoutes dans ce profil. Désactivez pour arrêter les ajouts.", "Bis zu 200 Wiedergaben in diesem Profil speichern. Bei Deaktivierung kommen keine neuen hinzu.", "Guarda hasta 200 reproducciones en este perfil. Al desactivarlo se dejan de añadir entradas.", "このプロフィールに直近200件まで保存します。オフにすると新しい履歴は追加されません。", "在此个人资料中保留最多 200 次播放记录。关闭后不再新增。", "在此個人檔案中保留最多 200 次播放記錄。關閉後不再新增。"];
    PRIVATE_SESSION: ["Private listening session", "Session d’écoute privée", "Private Sitzung", "Sesión privada", "プライベートセッション", "私人收听会话", "私人聆聽階段"];
    PRIVATE_HELP: ["Pause local history, session saves, banners and sharing. Apple Music may still record plays.", "Suspendez l’historique local, les sauvegardes de session, les bannières et le partage. Apple Music peut toujours enregistrer vos écoutes.", "Lokalen Verlauf, Sitzungsspeicherung, Banner und Teilen pausieren. Apple Music kann Wiedergaben weiter erfassen.", "Pausa el historial local, el guardado de sesión, los avisos y el uso compartido. Apple Music puede seguir registrando reproducciones.", "ローカル履歴、セッション保存、通知バナー、共有を一時停止します。Apple Musicは引き続き再生を記録する場合があります。", "暂停本地历史记录、会话保存、横幅和分享。Apple Music 仍可能记录播放情况。", "暫停本機歷史記錄、工作階段儲存、橫幅與分享。Apple Music 仍可能記錄播放情形。"];
    MORE_RESULTS: ["Show more results", "Afficher plus de résultats", "Weitere Ergebnisse anzeigen", "Mostrar más resultados", "検索結果をさらに表示", "显示更多结果", "顯示更多結果"];
    RETRY_SEARCH_PAGE: ["Retry loading more results", "Réessayer de charger la suite", "Weitere Ergebnisse erneut laden", "Reintentar cargar más resultados", "続きの読み込みを再試行", "重试载入更多结果", "重試載入更多結果"];
    DISMISS: ["Dismiss", "Fermer", "Schließen", "Cerrar", "閉じる", "关闭", "關閉"];
    CONNECT_LINK: ["Connect Apple Music to open this link.", "Connectez-vous à Apple Music pour ouvrir ce lien.", "Melde dich bei Apple Music an, um diesen Link zu öffnen.", "Conéctate a Apple Music para abrir este enlace.", "このリンクを開くにはApple Musicに接続してください。", "连接 Apple Music 以打开此链接。", "連接 Apple Music 以打開此連結。"];
    INCREASE_CONTRAST: ["Increase Contrast", "Augmenter le contraste", "Kontrast erhöhen", "Aumentar contraste", "コントラストを上げる", "增强对比度", "增加對比"];
    CONTRAST_DESCRIPTION: ["Make text, lyrics and control edges easier to distinguish.", "Renforcer la lisibilité du texte, des paroles et des contours.", "Text, Liedtexte und Bedienelemente deutlicher darstellen.", "Mejora la visibilidad del texto, las letras y los bordes de los controles.", "文字、歌詞、コントロールの境界を見やすくします。", "让文字、歌词和控件边缘更清晰。", "讓文字、歌詞和控制項邊緣更清晰。"];
    REDUCE_TRANSPARENCY: ["Reduce Transparency", "Réduire la transparence", "Transparenz reduzieren", "Reducir transparencia", "透明度を下げる", "降低透明度", "減少透明度"];
    TRANSPARENCY_DESCRIPTION: ["Use more opaque surfaces for Liquid Glass chrome and panels.", "Rendre les commandes et les panneaux Liquid Glass plus opaques.", "Liquid Glass für Bedienelemente und Bereiche undurchsichtiger machen.", "Aumenta la opacidad de los controles y paneles Liquid Glass.", "Liquid Glassのコントロールやパネルの透明度を下げます。", "降低 Liquid Glass 控件和面板的透明度。", "降低 Liquid Glass 控制項和面板的透明度。"];
    REDUCE_MOTION: ["Reduce Motion", "Réduire les animations", "Bewegung reduzieren", "Reducir movimiento", "視差効果を減らす", "减弱动态效果", "減少動態效果"];
    MOTION_DESCRIPTION: ["Replace spring transitions and crossfades with immediate updates.", "Remplacer les animations et les fondus par des changements immédiats.", "Animationen und Überblendungen durch direkte Wechsel ersetzen.", "Sustituye animaciones y fundidos por cambios inmediatos.", "アニメーションやフェードなしで即座に切り替えます。", "立即更新界面，不使用弹簧动画和淡入淡出。", "立即更新介面，不使用彈簧動畫和淡入淡出。"];
    HOME: ["Home", "Accueil", "Startseite", "Inicio", "ホーム", "主页", "首頁"];
    NEW_MUSIC: ["New", "Nouveautés", "Neu", "Novedades", "新着", "新发现", "最新"];
    RADIO: ["Radio", "Radio", "Radio", "Radio", "ラジオ", "广播", "廣播"];
    LIBRARY: ["Library", "Bibliothèque", "Mediathek", "Biblioteca", "ライブラリ", "资料库", "資料庫"];
    PINS: ["Pins", "Épingles", "Angeheftet", "Fijados", "ピン留め", "已置顶", "已釘選"];
    RETRY_PINS: ["Retry loading pins", "Recharger les épingles", "Erneut laden", "Volver a cargar fijados", "ピン留めを再読み込み", "重新载入置顶项目", "重新載入釘選項目"];
    EMPTY_PINS: ["No pinned playlists", "Aucune playlist épinglée", "Keine angehefteten Playlists", "Sin playlists fijadas", "固定したプレイリストはありません", "没有置顶的播放列表", "沒有釘選的播放列表"];
    RECENT: ["Recently Added", "Ajouts récents", "Zuletzt hinzugefügt", "Añadido recientemente", "最近追加した項目", "最近添加", "最近加入"];
    ARTISTS: ["Artists", "Artistes", "Künstler", "Artistas", "アーティスト", "艺人", "藝人"];
    ALBUMS: ["Albums", "Albums", "Alben", "Álbumes", "アルバム", "专辑", "專輯"];
    SONGS: ["Songs", "Titres", "Titel", "Canciones", "曲", "歌曲", "歌曲"];
    MADE_FOR_YOU: ["Made for You", "Pour vous", "Für dich", "Para ti", "あなたにおすすめ", "为你推荐", "為你推薦"];
    PLAYLISTS: ["Playlists", "Playlists", "Playlists", "Playlists", "プレイリスト", "播放列表", "播放列表"];
    ALL_PLAYLISTS: ["All Playlists", "Toutes les playlists", "Alle Playlists", "Todas las playlists", "すべてのプレイリスト", "所有播放列表", "所有播放列表"];
    FAVORITES: ["Favorite Songs", "Titres favoris", "Lieblingstitel", "Canciones favoritas", "お気に入りの曲", "喜爱的歌曲", "喜愛的歌曲"];
    RETRY_PLAYLISTS: ["Retry loading playlists", "Recharger les playlists", "Playlists erneut laden", "Volver a cargar playlists", "プレイリストを再読み込み", "重新载入播放列表", "重新載入播放列表"];
    NEW_PLAYLIST: ["New Playlist", "Nouvelle playlist", "Neue Playlist", "Nueva playlist", "新規プレイリスト", "新建播放列表", "新增播放列表"];
    ACCOUNT: ["Account", "Compte", "Account", "Cuenta", "アカウント", "账户", "帳號"];
    SEARCH: ["Search", "Rechercher", "Suchen", "Buscar", "検索", "搜索", "搜尋"];
    SEARCH_MUSIC: ["Search music", "Rechercher de la musique", "Musik suchen", "Buscar música", "ミュージックを検索", "搜索音乐", "搜尋音樂"];
    SEARCH_RESULTS: ["Search results", "Résultats de recherche", "Suchergebnisse", "Resultados de búsqueda", "検索結果", "搜索结果", "搜尋結果"];
    SHOW_RESULTS: ["Show search results", "Afficher les résultats", "Suchergebnisse anzeigen", "Mostrar resultados", "検索結果を表示", "显示搜索结果", "顯示搜尋結果"];
    RECENT_SEARCHES: ["Recent searches", "Recherches récentes", "Letzte Suchanfragen", "Búsquedas recientes", "最近の検索", "最近搜索", "最近搜尋"];
    NO_MATCH: ["No matching music.", "Aucun résultat.", "Keine passende Musik.", "No se encontraron resultados.", "一致する音楽はありません。", "没有匹配的音乐。", "沒有相符的音樂。"];
    CLEAR_SEARCH: ["Clear search", "Effacer la recherche", "Suche löschen", "Borrar búsqueda", "検索を消去", "清除搜索", "清除搜尋"];
    CLEAR_ALL: ["Clear All", "Tout effacer", "Alle löschen", "Borrar todo", "すべて消去", "全部清除", "全部清除"];
    TOP: ["Top Results", "Meilleurs résultats", "Toptreffer", "Mejores resultados", "上位の検索結果", "最佳结果", "最佳結果"];
    LOADING_SEARCH: ["Loading search results", "Chargement des résultats", "Suchergebnisse laden", "Cargando resultados", "検索結果を読み込み中", "正在载入搜索结果", "正在載入搜尋結果"];
    ARTIST: ["Artist", "Artiste", "Künstler", "Artista", "アーティスト", "艺人", "藝人"];
    ALBUM: ["Album", "Album", "Album", "Álbum", "アルバム", "专辑", "專輯"];
    SONG: ["Song", "Titre", "Titel", "Canción", "曲", "歌曲", "歌曲"];
    PLAYLIST: ["Playlist", "Playlist", "Playlist", "Playlist", "プレイリスト", "播放列表", "播放列表"];
    SETTINGS: ["Settings", "Réglages", "Einstellungen", "Ajustes", "設定", "设置", "設定"];
    GENERAL: ["General", "Général", "Allgemein", "General", "一般", "通用", "一般"];
    APPEARANCE: ["Appearance", "Apparence", "Erscheinungsbild", "Aspecto", "外観", "外观", "外觀"];
    LYRICS_QUEUE: ["Lyrics & Queue", "Paroles et file", "Liedtexte & Warteliste", "Letra y cola", "歌詞とキュー", "歌词与队列", "歌詞與佇列"];
    BINDINGS: ["Keybindings", "Raccourcis", "Tastenkürzel", "Atajos", "キーボード操作", "快捷键", "快速鍵"];
    QUALITY: ["Audio & Quality", "Audio et qualité", "Audio & Qualität", "Audio y calidad", "オーディオと音質", "音频与音质", "音訊與音質"];
    PLAYBACK: ["Playback", "Lecture", "Wiedergabe", "Reproducción", "再生", "播放", "播放"];
    OUTPUT: ["Output & DSP", "Sortie et DSP", "Ausgabe & DSP", "Salida y DSP", "出力とDSP", "输出与 DSP", "輸出與 DSP"];
    INTEGRATIONS: ["Integrations", "Intégrations", "Integrationen", "Integraciones", "外部連携", "集成", "整合"];
    STORAGE: ["Storage & Account", "Stockage et compte", "Speicher & Account", "Almacenamiento y cuenta", "ストレージとアカウント", "存储与账户", "儲存空間與帳號"];
    AUDIO: ["Audio", "Audio", "Audio", "Audio", "オーディオ", "音频", "音訊"];
    CONNECTIONS: ["Library & Connections", "Bibliothèque et connexions", "Mediathek & Verbindungen", "Biblioteca y conexiones", "ライブラリと接続", "资料库与连接", "資料庫與連線"];
    SYSTEM: ["System", "Système", "System", "Sistema", "システム", "系统", "系統"];
    SEARCH_SETTINGS: ["Search settings", "Rechercher dans les réglages", "Einstellungen suchen", "Buscar ajustes", "設定を検索", "搜索设置", "搜尋設定"];
    CLEAR_SETTINGS: ["Clear settings search", "Effacer la recherche de réglages", "Einstellungssuche löschen", "Borrar búsqueda de ajustes", "設定の検索を消去", "清除设置搜索", "清除設定搜尋"];
    RESTORE_DEFAULTS: ["Restore defaults", "Rétablir les réglages par défaut", "Standard wiederherstellen", "Restablecer valores", "デフォルトに戻す", "恢复默认设置", "回復預設值"];
    CLOSE: ["Close", "Fermer", "Schließen", "Cerrar", "閉じる", "关闭", "關閉"];
    SERVICES: ["Services", "Services", "Dienste", "Servicios", "サービス", "服务", "服務"];
    HIDE_APP: ["Hide Cortland", "Masquer Cortland", "Cortland ausblenden", "Ocultar Cortland", "Cortlandを非表示", "隐藏 Cortland", "隱藏 Cortland"];
    HIDE_OTHERS: ["Hide Others", "Masquer les autres", "Andere ausblenden", "Ocultar otras", "ほかを非表示", "隐藏其他", "隱藏其他"];
    SHOW_ALL: ["Show All", "Tout afficher", "Alle einblenden", "Mostrar todo", "すべて表示", "全部显示", "全部顯示"];
    QUIT: ["Quit Cortland", "Quitter Cortland", "Cortland beenden", "Salir de Cortland", "Cortlandを終了", "退出 Cortland", "結束 Cortland"];
    UNDO: ["Undo", "Annuler", "Widerrufen", "Deshacer", "取り消す", "撤销", "還原"];
    REDO: ["Redo", "Rétablir", "Wiederholen", "Rehacer", "やり直す", "重做", "重做"];
    CUT: ["Cut", "Couper", "Ausschneiden", "Cortar", "カット", "剪切", "剪下"];
    COPY: ["Copy", "Copier", "Kopieren", "Copiar", "コピー", "复制", "拷貝"];
    PASTE: ["Paste", "Coller", "Einsetzen", "Pegar", "ペースト", "粘贴", "貼上"];
    SELECT_ALL: ["Select All", "Tout sélectionner", "Alles auswählen", "Seleccionar todo", "すべてを選択", "全选", "全選"];
    FIND: ["Find…", "Rechercher…", "Suchen…", "Buscar…", "検索…", "查找…", "尋找…"];
    CLOSE_WINDOW: ["Close Window", "Fermer la fenêtre", "Fenster schließen", "Cerrar ventana", "ウインドウを閉じる", "关闭窗口", "關閉視窗"];
    FILE: ["File", "Fichier", "Ablage", "Archivo", "ファイル", "文件", "檔案"];
    EDIT: ["Edit", "Édition", "Bearbeiten", "Edición", "編集", "编辑", "編輯"];
    VIEW: ["View", "Présentation", "Darstellung", "Visualización", "表示", "显示", "顯示"];
    BACK: ["Back", "Retour", "Zurück", "Atrás", "戻る", "返回", "返回"];
    FORWARD: ["Forward", "Suivant", "Vorwärts", "Adelante", "進む", "前进", "向前"];
    SIDEBAR: ["Toggle Sidebar", "Afficher ou masquer la barre latérale", "Seitenleiste ein-/ausblenden", "Mostrar u ocultar barra lateral", "サイドバーの表示を切り替え", "切换边栏", "切換側邊欄"];
    CURRENT: ["Show Current Song", "Afficher le titre en cours", "Aktuellen Titel anzeigen", "Mostrar canción actual", "再生中の曲を表示", "显示当前歌曲", "顯示目前歌曲"];
    FULLSCREEN: ["Toggle Fullscreen Player", "Basculer le lecteur plein écran", "Vollbildplayer umschalten", "Alternar reproductor a pantalla completa", "フルスクリーン表示を切り替え", "切换全屏播放器", "切換全螢幕播放器"];
    PIN_WINDOW: ["Pin Window on Top", "Garder au premier plan", "Im Vordergrund halten", "Mantener encima", "常に手前に表示", "窗口置顶", "視窗置頂"];
    UNPIN_WINDOW: ["Unpin Window", "Ne plus garder au premier plan", "Nicht mehr im Vordergrund halten", "Dejar de mantener encima", "常に手前に表示を解除", "取消窗口置顶", "取消視窗置頂"];
    PIN_UNAVAILABLE: ["Pinning unavailable on this desktop", "Épinglage indisponible", "Anheften nicht verfügbar", "Fijación no disponible", "固定できません", "当前桌面不支持置顶", "目前桌面不支援置頂"];
    MINI_PLAYER: ["Mini Player", "Mini-lecteur", "Miniplayer", "Minirreproductor", "ミニプレーヤー", "迷你播放器", "迷你播放器"];
    TOGGLE_LYRICS: ["Toggle Lyrics", "Afficher ou masquer les paroles", "Liedtext ein-/ausblenden", "Mostrar u ocultar letra", "歌詞の表示を切り替え", "切换歌词", "切換歌詞"];
    TOGGLE_QUEUE: ["Toggle Queue", "Afficher ou masquer la file", "Warteliste ein-/ausblenden", "Mostrar u ocultar cola", "キューの表示を切り替え", "切换队列", "切換佇列"];
    CONTROLS: ["Controls", "Commandes", "Steuerung", "Controles", "コントロール", "控制", "控制"];
    PLAY_PAUSE: ["Play / Pause", "Lecture / Pause", "Wiedergabe / Pause", "Reproducir / Pausar", "再生 / 一時停止", "播放 / 暂停", "播放 / 暫停"];
    NEXT_TRACK: ["Next Track", "Titre suivant", "Nächster Titel", "Canción siguiente", "次の曲", "下一首", "下一首"];
    PREVIOUS_TRACK: ["Previous Track", "Titre précédent", "Vorheriger Titel", "Canción anterior", "前の曲", "上一首", "上一首"];
    SEEK_BACK: ["Seek Back", "Reculer", "Zurückspulen", "Retroceder", "巻き戻す", "快退", "倒轉"];
    SEEK_FORWARD: ["Seek Forward", "Avancer", "Vorspulen", "Avanzar", "早送り", "快进", "快轉"];
    TOGGLE_SHUFFLE: ["Toggle Shuffle", "Activer ou désactiver la lecture aléatoire", "Zufallswiedergabe umschalten", "Alternar reproducción aleatoria", "シャッフルを切り替え", "切换随机播放", "切換隨機播放"];
    CYCLE_REPEAT: ["Cycle Repeat", "Changer le mode de répétition", "Wiederholmodus wechseln", "Cambiar repetición", "リピートを切り替え", "切换循环模式", "切換重複模式"];
    VOLUME_UP: ["Volume Up", "Augmenter le volume", "Lauter", "Subir volumen", "音量を上げる", "调高音量", "調高音量"];
    VOLUME_DOWN: ["Volume Down", "Baisser le volume", "Leiser", "Bajar volumen", "音量を下げる", "调低音量", "調低音量"];
    TOGGLE_MUTE: ["Mute / Unmute", "Couper / Rétablir le son", "Ton aus / ein", "Silenciar / Activar sonido", "消音 / 消音解除", "静音 / 取消静音", "靜音 / 取消靜音"];
    PLAY_SONGS: ["Play All Songs", "Lire tous les titres", "Alle Titel wiedergeben", "Reproducir todas las canciones", "すべての曲を再生", "播放所有歌曲", "播放所有歌曲"];
    SHUFFLE_SONGS: ["Shuffle All Songs", "Lire tous les titres en aléatoire", "Alle Titel zufällig wiedergeben", "Reproducir todo aleatoriamente", "すべての曲をシャッフル", "随机播放所有歌曲", "隨機播放所有歌曲"];
    CANCEL_LOADING: ["Cancel Loading Songs", "Annuler le chargement des titres", "Laden der Titel abbrechen", "Cancelar carga de canciones", "曲の読み込みをキャンセル", "取消载入歌曲", "取消載入歌曲"];
    REFRESH_LIBRARY: ["Refresh Library", "Actualiser la bibliothèque", "Mediathek aktualisieren", "Actualizar biblioteca", "ライブラリを更新", "刷新资料库", "重新整理資料庫"];
    SWITCH_ACCOUNT: ["Switch Account…", "Changer de compte…", "Account wechseln…", "Cambiar de cuenta…", "アカウントを切り替え…", "切换账户…", "切換帳號…"];
    DISCONNECT: ["Disconnect and Quit", "Se déconnecter et quitter", "Trennen und beenden", "Desconectar y salir", "接続を解除して終了", "断开连接并退出", "中斷連線並結束"];
    WINDOW: ["Window", "Fenêtre", "Fenster", "Ventana", "ウインドウ", "窗口", "視窗"];
    MINIMIZE: ["Minimize", "Réduire", "Im Dock ablegen", "Minimizar", "しまう", "最小化", "縮到最小"];
    ZOOM: ["Zoom", "Zoom", "Zoomen", "Zoom", "拡大 / 縮小", "缩放", "縮放"];
    MAXIMIZE: ["Maximize / Restore", "Agrandir / Restaurer", "Maximieren / Wiederherstellen", "Maximizar / Restaurar", "最大化 / 元に戻す", "最大化 / 还原", "最大化 / 還原"];
    HELP: ["Help", "Aide", "Hilfe", "Ayuda", "ヘルプ", "帮助", "輔助說明"];
    SHORTCUTS: ["Keyboard Shortcuts", "Raccourcis clavier", "Tastaturkurzbefehle", "Atajos de teclado", "キーボードショートカット", "键盘快捷键", "鍵盤快速鍵"];
    CLEAR_RECENT: ["Clear all recent searches", "Effacer les recherches récentes", "Letzte Suchanfragen löschen", "Borrar búsquedas recientes", "最近の検索をすべて消去", "清除最近搜索", "清除最近搜尋"];
    RESULTS_FOR: ["Results for “{}”", "Résultats pour « {} »", "Ergebnisse für „{}“", "Resultados de «{}»", "「{}」の検索結果", "“{}”的搜索结果", "「{}」的搜尋結果"];
    REMOVE_RECENT: ["Remove {} from recent searches", "Supprimer « {} » des recherches récentes", "„{}“ aus letzten Suchanfragen entfernen", "Eliminar «{}» de búsquedas recientes", "最近の検索から「{}」を削除", "从最近搜索中移除“{}”", "從最近搜尋中移除「{}」"];
    SETTINGS_EMPTY: ["No settings match “{}”", "Aucun réglage pour « {} »", "Keine Einstellungen für „{}“", "No hay ajustes para «{}»", "「{}」に一致する設定はありません", "没有与“{}”匹配的设置", "沒有符合「{}」的設定"];
    FILTER: ["Filter {}", "Filtrer · {}", "{} filtern", "Filtrar · {}", "{}を絞り込む", "筛选{}", "篩選{}"];
    NO_MATCHES: ["No matches in this section.", "Aucun résultat dans cette section.", "Keine Treffer in diesem Bereich.", "Sin resultados en esta sección.", "このセクションに一致する項目はありません。", "此分区没有匹配项。", "此區段沒有相符項目。"];
    NO_ADDITIONS: ["No recent additions.", "Aucun ajout récent.", "Keine neuen Einträge.", "No hay novedades.", "最近追加した項目はありません。", "最近没有添加项目。", "最近沒有加入項目。"];
    NO_ARTISTS: ["No artists in your library.", "Aucun artiste dans la bibliothèque.", "Keine Künstler in deiner Mediathek.", "Sin artistas en tu biblioteca.", "ライブラリにアーティストがありません。", "资料库中没有艺人。", "資料庫中沒有藝人。"];
    NO_ALBUMS: ["No albums in your library.", "Aucun album dans la bibliothèque.", "Keine Alben in deiner Mediathek.", "Sin álbumes en tu biblioteca.", "ライブラリにアルバムがありません。", "资料库中没有专辑。", "資料庫中沒有專輯。"];
    NO_SONGS: ["No songs in your library.", "Aucun titre dans la bibliothèque.", "Keine Titel in deiner Mediathek.", "Sin canciones en tu biblioteca.", "ライブラリに曲がありません。", "资料库中没有歌曲。", "資料庫中沒有歌曲。"];
    DEMO: ["Offline Demo", "Démo hors ligne", "Offline-Demo", "Demo sin conexión", "オフラインデモ", "离线演示", "離線示範"];
    LOCAL: ["Local Library", "Bibliothèque locale", "Lokale Mediathek", "Biblioteca local", "ローカルライブラリ", "本地资料库", "本機資料庫"];
    PLAY: ["Play", "Lire", "Abspielen", "Reproducir", "再生", "播放", "播放"];
    PLAY_NOW: ["Play Now", "Lire maintenant", "Jetzt abspielen", "Reproducir ahora", "今すぐ再生", "立即播放", "立即播放"];
    PLAY_ALL: ["Play All", "Tout lire", "Alle abspielen", "Reproducir todo", "すべて再生", "全部播放", "全部播放"];
    PAUSE: ["Pause", "Pause", "Pause", "Pausar", "一時停止", "暂停", "暫停"];
    SHUFFLE: ["Shuffle", "Aléatoire", "Zufällig", "Aleatorio", "シャッフル", "随机播放", "隨機播放"];
    SHUFFLE_PLAY: ["Shuffle Play", "Lecture aléatoire", "Zufällig abspielen", "Reproducción aleatoria", "シャッフル再生", "随机播放", "隨機播放"];
    LYRICS: ["Lyrics", "Paroles", "Liedtext", "Letra", "歌詞", "歌词", "歌詞"];
    QUEUE: ["Queue", "File d’attente", "Warteliste", "Cola", "キュー", "队列", "佇列"];
    CLEAR_QUEUE: ["Clear queue", "Vider la file", "Warteliste leeren", "Vaciar cola", "キューを消去", "清空队列", "清除佇列"];
    PLAY_NEXT: ["Play Next", "Lire ensuite", "Als Nächstes spielen", "Reproducir a continuación", "次に再生", "下一首播放", "接著播放"];
    PLAY_AFTER: ["Play After", "Lire après", "Danach abspielen", "Reproducir después de", "後で再生", "在此之后播放", "在此之後播放"];
    ENQUEUE: ["Add to Queue", "Ajouter à la file", "Zur Warteliste hinzufügen", "Añadir a la cola", "キューに追加", "添加到队列", "加入佇列"];
    MUTE: ["Mute", "Couper le son", "Stummschalten", "Silenciar", "消音", "静音", "靜音"];
    UNMUTE: ["Unmute", "Rétablir le son", "Ton einschalten", "Activar sonido", "消音解除", "取消静音", "取消靜音"];
    VOLUME: ["Volume", "Volume", "Lautstärke", "Volumen", "音量", "音量", "音量"];
    POSITION: ["Playback Position", "Position de lecture", "Wiedergabeposition", "Posición de reproducción", "再生位置", "播放位置", "播放位置"];
    REPEAT_ONE: ["Repeat One", "Répéter le titre", "Titel wiederholen", "Repetir una", "1曲リピート", "单曲循环", "單曲重複"];
    REPEAT_ALL: ["Repeat All", "Tout répéter", "Alle wiederholen", "Repetir todo", "すべてリピート", "全部循环", "全部重複"];
    REPEAT_OFF: ["Repeat Off", "Répétition désactivée", "Wiederholen aus", "Sin repetición", "リピートオフ", "关闭循环", "關閉重複"];
    OPEN_FULLSCREEN: ["Open Fullscreen Player", "Ouvrir le lecteur plein écran", "Vollbildplayer öffnen", "Abrir a pantalla completa", "フルスクリーンプレーヤーを開く", "打开全屏播放器", "開啟全螢幕播放器"];
    REMOVE_FAVORITE: ["Remove from Favorites", "Retirer des favoris", "Aus Favoriten entfernen", "Quitar de favoritos", "お気に入りから削除", "取消喜爱", "取消喜愛"];
    ADD_FAVORITE: ["Add to favorites", "Ajouter aux favoris", "Zu Favoriten hinzufügen", "Añadir a favoritos", "お気に入りに追加", "添加到喜爱", "加入喜愛"];
    FAVORITE: ["Favorite", "Ajouter aux favoris", "Favorisieren", "Marcar como favorito", "お気に入りに追加", "设为喜爱", "設為喜愛"];
    HIDE_SIDEBAR: ["Hide sidebar", "Masquer la barre latérale", "Seitenleiste ausblenden", "Ocultar barra lateral", "サイドバーを非表示", "隐藏边栏", "隱藏側邊欄"];
    SHOW_SIDEBAR: ["Show sidebar", "Afficher la barre latérale", "Seitenleiste einblenden", "Mostrar barra lateral", "サイドバーを表示", "显示边栏", "顯示側邊欄"];
    COPY_LINK: ["Copy Link", "Copier le lien", "Link kopieren", "Copiar enlace", "リンクをコピー", "复制链接", "拷貝連結"];
    SHARE: ["Share", "Partager", "Teilen", "Compartir", "共有", "分享", "分享"];
    MORE_ACTIONS: ["More actions", "Plus d’actions", "Weitere Aktionen", "Más acciones", "その他の操作", "更多操作", "更多操作"];
    PLAY_ALBUM: ["Play Album", "Lire l’album", "Album abspielen", "Reproducir álbum", "アルバムを再生", "播放专辑", "播放專輯"];
    PLAY_PLAYLIST: ["Play Playlist", "Lire la playlist", "Playlist abspielen", "Reproducir playlist", "プレイリストを再生", "播放列表", "播放整個列表"];
    EDIT_PLAYLIST: ["Edit Playlist…", "Modifier la playlist…", "Playlist bearbeiten…", "Editar playlist…", "プレイリストを編集…", "编辑播放列表…", "編輯播放列表…"];
    DELETE_PLAYLIST: ["Delete Playlist…", "Supprimer la playlist…", "Playlist löschen…", "Eliminar playlist…", "プレイリストを削除…", "删除播放列表…", "刪除播放列表…"];
    EDIT_TRACKS: ["Edit Tracks…", "Modifier les titres…", "Titel bearbeiten…", "Editar canciones…", "曲を編集…", "编辑歌曲…", "編輯歌曲…"];
    UNPIN: ["Unpin Playlist", "Désépingler la playlist", "Playlist lösen", "Desfijar playlist", "ピン留めを解除", "取消置顶播放列表", "取消釘選播放列表"];
    PIN: ["Pin Playlist", "Épingler la playlist", "Playlist anheften", "Fijar playlist", "プレイリストをピン留め", "置顶播放列表", "釘選播放列表"];
    MOVE_NEXT: ["Move to Play Next", "Lire en suivant", "An den Anfang verschieben", "Mover al principio", "次に再生する位置へ移動", "移至下一首", "移至下一首"];
    MOVE_AFTER: ["Move After", "Déplacer après", "Verschieben nach", "Mover después de", "後ろに移動", "移至之后", "移至之後"];
    MOVE_END: ["Move to End", "Déplacer à la fin", "Ans Ende verschieben", "Mover al final", "最後に移動", "移至末尾", "移到最後"];
    REMOVE_QUEUE: ["Remove from Queue", "Retirer de la file", "Aus Warteliste entfernen", "Quitar de la cola", "キューから削除", "从队列移除", "從佇列移除"];
    ADD_LIBRARY: ["Add to Library", "Ajouter à la bibliothèque", "Zur Mediathek hinzufügen", "Añadir a la biblioteca", "ライブラリに追加", "添加到资料库", "加入資料庫"];
    ADD_PLAYLIST: ["Add to Playlist", "Ajouter à une playlist", "Zur Playlist hinzufügen", "Añadir a playlist", "プレイリストに追加", "添加到播放列表", "加入播放列表"];
    MOVE_UP: ["Move Up in Playlist", "Monter dans la playlist", "In Playlist nach oben", "Subir en la playlist", "プレイリストで上に移動", "在播放列表中上移", "在播放列表中上移"];
    MOVE_DOWN: ["Move Down in Playlist", "Descendre dans la playlist", "In Playlist nach unten", "Bajar en la playlist", "プレイリストで下に移動", "在播放列表中下移", "在播放列表中下移"];
    REMOVE_PLAYLIST: ["Remove from Playlist", "Retirer de la playlist", "Aus Playlist entfernen", "Quitar de la playlist", "プレイリストから削除", "从播放列表移除", "從播放列表移除"];
    GO_ALBUM: ["Go to Album", "Voir l’album", "Zum Album", "Ir al álbum", "アルバムを表示", "前往专辑", "前往專輯"];
    GO_ARTIST: ["Go to Artist", "Voir l’artiste", "Zum Künstler", "Ir al artista", "アーティストを表示", "前往艺人", "前往藝人"];
    CONTEXT: ["Show Playing Context", "Voir la source de lecture", "Wiedergabequelle anzeigen", "Mostrar origen", "再生元を表示", "显示播放来源", "顯示播放來源"];
    UNDO_LESS: ["Undo Suggest Less", "Annuler « Suggérer moins »", "Weniger vorschlagen widerrufen", "Deshacer sugerir menos", "おすすめを減らすを取り消す", "撤销减少推荐", "復原減少推薦"];
    LESS: ["Suggest Less", "Suggérer moins", "Weniger vorschlagen", "Sugerir menos", "おすすめを減らす", "减少推荐", "減少推薦"];
    SHARE_DIALOG: ["Share…", "Partager…", "Teilen…", "Compartir…", "共有…", "分享…", "分享…"];
    OPEN_APPLE: ["Open in Apple Music", "Ouvrir dans Apple Music", "In Apple Music öffnen", "Abrir en Apple Music", "Apple Musicで開く", "在 Apple Music 中打开", "在 Apple Music 中打開"];
    PAUSE_STATION: ["Pause Station", "Suspendre la station", "Sender pausieren", "Pausar emisora", "ステーションを一時停止", "暂停电台", "暫停電台"];
    PLAY_STATION: ["Play Station", "Écouter la station", "Sender abspielen", "Reproducir emisora", "ステーションを再生", "播放电台", "播放電台"];
    PAUSE_VIDEO: ["Pause Video", "Suspendre la vidéo", "Video pausieren", "Pausar vídeo", "ビデオを一時停止", "暂停视频", "暫停影片"];
    PLAY_VIDEO: ["Play Video", "Lire la vidéo", "Video abspielen", "Reproducir vídeo", "ビデオを再生", "播放视频", "播放影片"];
    MUSIC_ACTIONS: ["Music actions", "Actions musicales", "Musikaktionen", "Acciones de música", "ミュージックの操作", "音乐操作", "音樂操作"];
    PLAY_TITLE: ["Play {}", "Lire {}", "{} abspielen", "Reproducir {}", "「{}」を再生", "播放“{}”", "播放「{}」"];
    RETRY: ["Try Again", "Réessayer", "Erneut versuchen", "Reintentar", "再試行", "重试", "再試一次"];
    WRITERS: ["Written by {}", "Écrit par {}", "Geschrieben von {}", "Composición de {}", "作詞・作曲：{}", "词曲作者：{}", "詞曲作者：{}"];
    FINDING_RELATED: ["Finding related songs", "Recherche de titres similaires", "Ähnliche Titel suchen", "Buscando canciones similares", "関連する曲を検索中", "正在查找相关歌曲", "正在尋找相關歌曲"];
    EDIT_UNDONE: ["Change undone", "Modification annulée", "Änderung widerrufen", "Cambio deshecho", "変更を取り消しました", "已撤销更改", "已還原更改"];
    EDIT_REDONE: ["Change restored", "Modification rétablie", "Änderung wiederhergestellt", "Cambio rehecho", "変更をやり直しました", "已重做更改", "已重做更改"];
    ADDED_TO: ["{} added to “{}”", "{} · Ajout à « {} »", "{} zu „{}“ hinzugefügt", "{} · Añadido a «{}»", "{}を「{}」に追加しました", "已将{}添加到“{}”", "已將{}加入「{}」"];
    REMOVED_FROM: ["{} removed from “{}”", "{} · Retrait de « {} »", "{} aus „{}“ entfernt", "{} · Quitado de «{}»", "{}を「{}」から削除しました", "已将{}从“{}”移除", "已將{}從「{}」移除"];
    QUEUE_ADDED: ["{} added to queue", "{} · Ajout à la file", "{} zur Warteliste hinzugefügt", "{} · Añadido a la cola", "{}をキューに追加しました", "已将{}添加到队列", "已將{}加入佇列"];
    QUEUE_REMOVED: ["{} removed from queue", "{} · Retrait de la file", "{} aus Warteliste entfernt", "{} · Quitado de la cola", "{}をキューから削除しました", "已将{}从队列移除", "已將{}從佇列移除"];
    PLAYLIST_REORDERED: ["“{}” reordered", "« {} » réorganisée", "„{}“ neu sortiert", "«{}» reordenada", "「{}」を並べ替えました", "已重新排序“{}”", "已重新排序「{}」"];
    PLAYLIST_UPDATED: ["“{}” updated", "« {} » modifiée", "„{}“ aktualisiert", "«{}» actualizada", "「{}」を更新しました", "已更新“{}”", "已更新「{}」"];
    PINNED: ["“{}” pinned", "« {} » épinglée", "„{}“ angeheftet", "«{}» fijada", "「{}」をピン留めしました", "已置顶“{}”", "已釘選「{}」"];
    UNPINNED: ["“{}” unpinned", "« {} » désépinglée", "„{}“ gelöst", "«{}» desfijada", "「{}」のピン留めを解除しました", "已取消置顶“{}”", "已取消釘選「{}」"];
    FAVORITED: ["{} added to Favorites", "{} · Ajout aux favoris", "{} zu Favoriten hinzugefügt", "{} · Añadido a favoritos", "{}をお気に入りに追加しました", "已将{}添加到喜爱", "已將{}加入喜愛"];
    UNFAVORITED: ["{} removed from Favorites", "{} · Retrait des favoris", "{} aus Favoriten entfernt", "{} · Quitado de favoritos", "{}をお気に入りから削除しました", "已将{}从喜爱中移除", "已將{}從喜愛移除"];
    SUGGESTED_LESS: ["{} will be suggested less", "{} · Moins de suggestions", "{} wird seltener vorgeschlagen", "{} · Menos sugerencias", "{}のおすすめを減らします", "将减少推荐{}", "將減少推薦{}"];
    SUGGESTED_AGAIN: ["{} can be suggested again", "{} · Suggestions rétablies", "{} wird wieder vorgeschlagen", "{} · Sugerencias restablecidas", "{}のおすすめを元に戻しました", "已恢复推荐{}", "已恢復推薦{}"];
    QUEUE_CLEARED: ["Queue section cleared", "Section de la file effacée", "Wartelistenabschnitt geleert", "Sección de la cola vaciada", "キューのセクションを消去しました", "已清除队列部分", "已清除佇列區段"];
    HISTORY_CLEARED: ["History cleared", "Historique effacé", "Verlauf gelöscht", "Historial borrado", "履歴を消去しました", "已清除历史记录", "已清除播放記錄"];
    AUTOPLAY_CLEARED: ["Autoplay cleared", "Lecture auto effacée", "Automatische Titel gelöscht", "Reproducción automática vaciada", "自動再生を消去しました", "已清除自动播放", "已清除自動播放"];
    PLAYLIST_CHANGED: ["“{}” changed somewhere else. Your edit was not saved.", "« {} » a changé ailleurs. Votre modification n’a pas été enregistrée.", "„{}“ wurde anderswo geändert. Deine Änderung wurde nicht gesichert.", "«{}» cambió en otro lugar. Tu cambio no se guardó.", "「{}」が別の場所で変更されたため、編集は保存されませんでした。", "“{}”已在其他位置更改，您的编辑未保存。", "「{}」已在其他位置更改，你的編輯未儲存。"];
    ADD_TO: ["Add to “{}”", "Ajouter à « {} »", "Zu „{}“ hinzufügen", "Añadir a «{}»", "「{}」に追加", "添加到“{}”", "加入「{}」"];
    MOVE_HERE: ["Move here", "Déplacer ici", "Hierher bewegen", "Mover aquí", "ここに移動", "移到这里", "移到這裡"];
    ADD_HERE: ["Add here", "Ajouter ici", "Hier hinzufügen", "Añadir aquí", "ここに追加", "添加到这里", "加到這裡"];
    CLEAR_SELECTION: ["Clear selection", "Effacer la sélection", "Auswahl aufheben", "Borrar selección", "選択を解除", "清除选择", "清除選取"];
    SELECT_SONGS: ["Select", "Sélectionner", "Auswählen", "Seleccionar", "選択", "选择", "選取"];
    PLAYING_NEXT: ["Playing Next", "À suivre", "Als Nächstes", "A continuación", "次に再生", "接下来播放", "接著播放"];
    LOADING_SONGS: ["Loading songs", "Chargement des titres", "Titel werden geladen", "Cargando canciones", "曲を読み込み中", "正在载入歌曲", "正在載入歌曲"];
    EMPTY_QUEUE: ["There's no music in the queue.", "La file d’attente est vide.", "Die Warteliste ist leer.", "No hay música en la cola.", "キューに曲がありません。", "队列中没有音乐。", "佇列中沒有音樂。"];
    CONTINUE_PLAYING: ["Continue Playing", "Reprendre", "Weiter mit", "Continuar con", "続けて再生", "继续播放", "繼續播放"];
    PLAYING: ["Playing", "En lecture", "Wiedergabe", "En reproducción", "再生中", "正在播放", "正在播放"];
    CLEAR_SOURCE: ["Clear playback source", "Effacer la source de lecture", "Wiedergabequelle löschen", "Borrar origen de reproducción", "再生元を消去", "清除播放来源", "清除播放來源"];
    QUEUED_AFTER: ["Queued After", "Après", "Nach", "Después de", "次の後に再生", "排在此后", "排在此後"];
    CLEAR_AFTER: ["Clear queued after", "Effacer les titres ajoutés après", "Nachfolgende Titel entfernen", "Borrar canciones posteriores", "後で再生する曲を消去", "清除后续歌曲", "清除後續歌曲"];
    QUEUED_LAST: ["Queued Last", "En dernier", "Am Ende", "Al final", "最後に再生", "最后播放", "最後播放"];
    CLEAR_LAST: ["Clear queued last", "Effacer les derniers titres", "Letzte Titel entfernen", "Borrar últimas canciones", "最後に再生する曲を消去", "清除末尾歌曲", "清除末尾歌曲"];
    AUTOPLAY: ["Autoplay", "Lecture auto", "Automatische Wiedergabe", "Reproducción automática", "自動再生", "自动播放", "自動播放"];
    CLEAR_AUTOPLAY: ["Clear autoplay", "Effacer la lecture auto", "Automatische Titel löschen", "Vaciar reproducción automática", "自動再生を消去", "清除自动播放", "清除自動播放"];
    HISTORY: ["History", "Historique", "Verlauf", "Historial", "履歴", "历史记录", "播放記錄"];
    CLEAR_HISTORY: ["Clear history", "Effacer l’historique", "Verlauf löschen", "Borrar historial", "履歴を消去", "清除历史记录", "清除播放記錄"];
    AUTOPLAY_OFF: ["Turn Autoplay off", "Désactiver la lecture auto", "Automatische Wiedergabe ausschalten", "Desactivar reproducción automática", "自動再生をオフにする", "关闭自动播放", "關閉自動播放"];
    AUTOPLAY_ON: ["Turn Autoplay on", "Activer la lecture auto", "Automatische Wiedergabe einschalten", "Activar reproducción automática", "自動再生をオンにする", "打开自动播放", "開啟自動播放"];
    REPEATING_ONE: ["Repeating this song", "Répétition du titre", "Dieser Titel wird wiederholt", "Repitiendo esta canción", "この曲をリピート中", "正在循环播放此歌曲", "正在重複播放這首歌"];
    REPEATING_SOURCE: ["Repeating {} from source", "Répétition de la source · {}", "Quelle wiederholen · {}", "Repitiendo el origen · {}", "再生元の{}をリピート中", "正在循环播放来源中的{}", "正在重複播放來源中的{}"];
    MOVE_FRONT: ["Move to Front", "Placer en tête", "An den Anfang", "Mover al principio", "先頭に移動", "移至开头", "移至開頭"];
    DRAG_REORDER: ["Drag to reorder", "Faire glisser pour réorganiser", "Zum Sortieren ziehen", "Arrastra para reordenar", "ドラッグして並べ替え", "拖动以重新排序", "拖移以重新排序"];
}

#[test]
fn navigation_uses_the_metadata_locale() {
    for (tag, label) in [
        ("und", "Library"),
        ("fr_CA", "Bibliothèque"),
        ("de", "Mediathek"),
        ("es-MX", "Biblioteca"),
        ("ja", "ライブラリ"),
        ("zh-Hans", "资料库"),
        ("zh-Hant", "資料庫"),
    ] {
        assert_eq!(
            LIBRARY.0[crate::metadata::Metadata::new(tag).language_index()],
            label
        );
    }
}

#[test]
fn playlist_text_cannot_inject_translation_slots() {
    let template = Label(["{} + {}"; 7]);
    assert_eq!(template.with_pair("Mix {}", "3"), "Mix {} + 3");
}
