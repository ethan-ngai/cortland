//! Desktop sign-in labels and translations of fixed native helper diagnostics.
use super::Label;
pub use super::dialogs::CANCEL;

translations! {
    REVEAL: ["Show profile folder", "Afficher le dossier", "Profilordner zeigen", "Mostrar carpeta", "フォルダを表示", "显示资料文件夹", "顯示資料夾"];
    LOCAL_ONLY: ["Cortland will quit. Your profile and credentials stay on this device. Open the profile folder to remove it manually after quitting. Apple access is not revoked.", "Cortland va quitter. Le profil et les identifiants restent sur cet appareil. Ouvrez le dossier pour le supprimer après avoir quitté. L’accès Apple reste actif.", "Cortland wird beendet. Profil und Anmeldedaten bleiben lokal. Öffne den Ordner, um ihn nach dem Beenden zu löschen. Der Apple-Zugriff bleibt bestehen.", "Cortland se cerrará. El perfil y las credenciales quedan aquí. Abre la carpeta para eliminarla después de salir. El acceso de Apple sigue activo.", "Cortland を終了します。プロファイルと認証情報は端末に残ります。必要ならフォルダを開き、終了後に削除してください。Apple の認証は解除されません。", "Cortland 将退出。个人资料和凭据会保留在本机。可打开文件夹并在退出后手动删除。Apple 授权不会撤销。", "Cortland 將結束。個人資料和憑證會保留在本機。可開啟資料夾並在結束後手動刪除。Apple 授權不會撤銷。"];
    END_SESSION: ["Cortland will quit and end this session. Saved accounts and browser access stay unchanged.", "Cortland quittera et mettra fin à cette session. Les comptes enregistrés et l’accès du navigateur resteront inchangés.", "Cortland beendet diese Sitzung und wird geschlossen. Gespeicherte Accounts und der Browserzugriff bleiben unverändert.", "Cortland cerrará esta sesión y saldrá. Las cuentas guardadas y el acceso del navegador no cambiarán.", "このセッションを終了して Cortland を閉じます。保存済みのアカウントやブラウザのアクセス権は変更されません。", "Cortland 将结束本次会话并退出。已保存的账户和浏览器访问权限保持不变。", "Cortland 將結束本次工作階段並退出。已儲存的帳號和瀏覽器存取權限維持不變。"];
    LEAVE: ["Disconnect Apple Music?", "Déconnecter Apple Music ?", "Apple Music trennen?", "¿Desconectar Apple Music?", "Apple Music の接続を解除しますか？", "断开 Apple Music？", "中斷 Apple Music？"];
    OTHER: ["Use another account", "Utiliser un autre compte", "Anderen Account nutzen", "Usar otra cuenta", "別のアカウントを使用", "使用其他账户", "使用其他帳號"];
    RETRY_PLAYER: ["Open Cortland", "Ouvrir Cortland", "Cortland öffnen", "Abrir Cortland", "Cortland を開く", "打开 Cortland", "打開 Cortland"];
    FINISH: ["Opening your library…", "Ouverture de la bibliothèque…", "Mediathek wird geöffnet…", "Abriendo tu biblioteca…", "ライブラリを開いています…", "正在打开资料库…", "正在打開資料庫…"];
    LAST: ["Incorrect code. One attempt left.", "Code incorrect. Dernier essai.", "Falscher Code. Noch ein Versuch.", "Código incorrecto. Queda un intento.", "コードが違います。あと1回です。", "验证码错误。还可尝试一次。", "驗證碼錯誤。還可嘗試一次。"];
    EXPIRES: ["Code expires in", "Expiration dans", "Gültig für", "El código caduca en", "有効期限まで", "验证码剩余时间", "驗證碼剩餘時間"];
    NO_CODE: ["Didn’t get a code?", "Code non reçu ?", "Keinen Code erhalten?", "¿No recibiste el código?", "コードが届かない場合", "没收到验证码？", "未收到驗證碼？"];
    HELP: ["Get help", "Obtenir de l’aide", "Hilfe", "Obtener ayuda", "ヘルプ", "获取帮助", "取得協助"];
    FORGOT: ["Forgot password?", "Mot de passe oublié ?", "Passwort vergessen?", "¿Olvidaste tu contraseña?", "パスワードをお忘れですか？", "忘记密码？", "忘記密碼？"];
    ADVANCED: ["Advanced", "Avancé", "Erweitert", "Avanzado", "詳細設定", "高级", "進階"];
    BROWSE: ["Browse", "Parcourir", "Auswählen", "Explorar", "選択", "浏览", "瀏覽"];
    CHOOSE: ["Choose folder", "Choisir un dossier", "Ordner wählen", "Elegir carpeta", "フォルダを選択", "选择文件夹", "選擇資料夾"];
    INSTRUCTIONS: ["Setup instructions", "Instructions", "Anleitung", "Instrucciones", "設定手順", "设置说明", "設定說明"];
    NOT_FOUND: ["Couldn’t find the playback files. Check the folder or try setup again.", "Fichiers introuvables. Vérifiez le dossier ou recommencez.", "Dateien nicht gefunden. Prüfe den Ordner oder wiederhole die Einrichtung.", "No se encontraron los archivos. Revisa la carpeta o repite la configuración.", "再生ファイルが見つかりません。フォルダを確認してください。", "找不到播放文件。请检查文件夹或重新设置。", "找不到播放檔案。請檢查資料夾或重新設定。"];
    GUIDE: ["Follow the setup instructions, then choose the folder you set up.", "Choisissez le dossier de lecture ou consultez les instructions.", "Wähle den Wiedergabeordner oder folge der Anleitung.", "Elige la carpeta de reproducción o sigue las instrucciones.", "再生フォルダを選ぶか、設定手順に従ってください。", "选择播放文件夹或按照说明设置。", "選擇播放資料夾或依照說明設定。"];
    INSTALL: ["Set up Apple Music", "Configurer Apple Music", "Apple Music einrichten", "Configurar Apple Music", "Apple Music を設定", "设置 Apple Music", "設定 Apple Music"];
    CONNECT: ["Connect Apple Music", "Connecter Apple Music", "Apple Music verbinden", "Conectar Apple Music", "Apple Music に接続", "连接 Apple Music", "連接 Apple Music"];
    LISTEN: ["Listen to your Apple Music library in Cortland.", "Connectez votre abonnement Apple Music pour écouter votre bibliothèque dans Cortland.", "Verbinde dein Apple Music-Abo, um deine Mediathek in Cortland zu hören.", "Conecta tu suscripción a Apple Music para escuchar tu biblioteca en Cortland.", "Apple Music に接続して Cortland でライブラリを聴けます。", "连接 Apple Music 订阅，在 Cortland 中收听你的资料库。", "連接 Apple Music 訂閱，在 Cortland 中聆聽你的資料庫。"];
    INTRO: ["Welcome to Cortland", "Bienvenue dans Cortland", "Willkommen bei Cortland", "Te damos la bienvenida a Cortland", "Cortland へようこそ", "欢迎使用 Cortland", "歡迎使用 Cortland"];
    ACCOUNT: ["Apple ID", "Compte Apple", "Apple Account", "Cuenta de Apple", "Apple Account", "Apple 账户", "Apple 帳號"];
    PASSWORD: ["Password", "Mot de passe", "Passwort", "Contraseña", "パスワード", "密码", "密碼"];
    CODE: ["Verification code", "Code de validation", "Bestätigungscode", "Código de verificación", "確認コード", "验证码", "驗證碼"];
    HELPER_PATH: ["Native helper", "Exécutable auxiliaire", "Natives Hilfsprogramm", "Ejecutable auxiliar", "ネイティブヘルパー", "本机辅助程序", "原生輔助程式"];
    RUNTIME_PATH: ["Runtime folder", "Dossier du moteur", "Laufzeitordner", "Carpeta del motor", "ランタイムフォルダ", "运行时文件夹", "執行環境檔案夾"];
    PROFILE_PATH: ["Profile folder", "Dossier du profil", "Profilordner", "Carpeta del perfil", "プロファイルフォルダ", "个人资料文件夹", "個人檔案資料夾"];
    EMAIL_REQUIRED: ["Enter your Apple ID.", "Saisissez l’adresse e-mail de votre compte Apple.", "Gib die E-Mail-Adresse deines Apple Accounts ein.", "Introduce el correo de tu cuenta de Apple.", "Apple Account のメールアドレスを入力してください。", "请输入 Apple 账户的电子邮件地址。", "請輸入 Apple 帳號的電子郵件地址。"];
    HELPER_MISSING: ["Native helper binary wasn't found.", "Exécutable auxiliaire introuvable.", "Hilfsprogramm nicht gefunden.", "No se encontró el ejecutable auxiliar.", "ヘルパーが見つかりません。", "找不到本机辅助程序。", "找不到原生輔助程式。"];
    RUNTIME_MISSING: ["Runtime folder wasn't found.", "Dossier du moteur introuvable.", "Laufzeitordner nicht gefunden.", "No se encontró la carpeta del motor.", "ランタイムフォルダが見つかりません。", "找不到运行时文件夹。", "找不到執行環境檔案夾。"];
    PROFILE_REQUIRED: ["Enter a folder path for your subscriber profile.", "Indiquez le dossier du profil d’abonné.", "Gib den Ordner für dein Aboprofil an.", "Indica la carpeta de tu perfil de suscriptor.", "登録者プロファイルのフォルダを指定してください。", "请输入订阅者个人资料的文件夹路径。", "請輸入訂閱者個人檔案的資料夾路徑。"];
    PASSWORD_REQUIRED: ["Enter your password.", "Saisissez votre mot de passe.", "Gib dein Passwort ein.", "Introduce tu contraseña.", "パスワードを入力してください。", "请输入密码。", "請輸入密碼。"];
    PATHS_REQUIRED: ["Configure valid helper and runtime paths first.", "Vérifiez les chemins de l’auxiliaire et du moteur.", "Prüfe zuerst die Pfade für Hilfsprogramm und Laufzeitumgebung.", "Comprueba las rutas del auxiliar y del motor.", "ヘルパーとランタイムのパスを確認してください。", "请先检查辅助程序和运行时路径。", "請先檢查輔助程式和執行環境路徑。"];
    CODE_REQUIRED: ["Enter the 6-digit verification code.", "Saisissez le code à six chiffres.", "Gib den sechsstelligen Code ein.", "Introduce el código de seis dígitos.", "6桁の確認コードを入力してください。", "请输入 6 位验证码。", "請輸入 6 位數驗證碼。"];
    EXPIRED: ["This verification request expired.", "Cette demande de validation a expiré.", "Diese Bestätigungsanfrage ist abgelaufen.", "La solicitud de verificación ha caducado.", "確認リクエストの有効期限が切れました。", "此验证请求已过期。", "此驗證要求已過期。"];
    START_FAILED: ["Could not start sign-in.", "Impossible de lancer la connexion.", "Anmeldung konnte nicht gestartet werden.", "No se pudo iniciar la conexión.", "サインインを開始できませんでした。", "无法开始登录。", "無法開始登入。"];
    RETRY: ["Incorrect verification code. Try the new code.", "Code incorrect. Essayez le nouveau code.", "Falscher Code. Versuche den neuen Code.", "Código incorrecto. Prueba el nuevo código.", "確認コードが違います。新しいコードをお試しください。", "验证码不正确。请尝试新验证码。", "驗證碼不正確。請嘗試新的驗證碼。"];
    REOPEN: ["Connected. Reopen Cortland to start playback.", "Connexion réussie. Rouvrez Cortland pour lancer la lecture.", "Verbunden. Öffne Cortland für die Wiedergabe erneut.", "Conectado. Vuelve a abrir Cortland para reproducir música.", "接続しました。再生するには Cortland を開き直してください。", "已连接。请重新打开 Cortland 开始播放。", "已連線。請重新開啟 Cortland 開始播放。"];
    SETUP: ["Apple Music Runtime", "Moteur Apple Music", "Apple Music einrichten", "Motor de Apple Music", "Apple Music の設定", "Apple Music 运行环境", "Apple Music 執行環境"];
    SETUP_HELP: ["Choose the helper file and folders.", "Choisissez le fichier et les dossiers.", "Wähle die Datei und die Ordner.", "Elige el archivo y las carpetas.", "ファイルとフォルダを選択します。", "选择辅助程序文件和文件夹。", "選擇輔助程式檔案和資料夾。"];
    TWO_FACTOR: ["Two-Factor Authentication", "Identification à deux facteurs", "Zwei-Faktor-Anmeldung", "Autenticación de dos factores", "2ファクタ認証", "双重认证", "雙重認證"];
    CODE_HELP: ["Enter the 6-digit code sent to your trusted devices.", "Entrez les six chiffres reçus sur vos appareils de confiance.", "Gib den sechsstelligen Code von deinen vertrauenswürdigen Geräten ein.", "Introduce los seis dígitos enviados a tus dispositivos de confianza.", "信頼できるデバイスに届いた6桁のコードを入力してください。", "输入发送到受信任设备的 6 位验证码。", "輸入傳送到受信任裝置的 6 位數驗證碼。"];
    REFRESH: ["Refreshing Session", "Actualisation de la session", "Sitzung erneuern", "Renovando sesión", "セッションを更新中", "正在刷新会话", "正在更新連線階段"];
    TITLE: ["Sign in to Apple Music", "Connexion à Apple Music", "Bei Apple Music anmelden", "Inicia sesión en Apple Music", "Apple Music にサインイン", "登录 Apple Music", "登入 Apple Music"];
    CANCELING: ["Canceling...", "Annulation…", "Abbrechen…", "Cancelando…", "キャンセル中…", "正在取消…", "正在取消…"];
    ACCESS_DENIED: ["Apple Music couldn’t authorize this request.", "Apple Music n’a pas pu autoriser cette demande.", "Apple Music konnte diese Anfrage nicht autorisieren.", "Apple Music no pudo autorizar esta solicitud.", "Apple Music はこのリクエストを承認できませんでした。", "Apple Music 无法授权此请求。", "Apple Music 無法授權此要求。"];
    REAUTH: ["Your session expired. Sign in again to continue.", "Session expirée. Reconnectez-vous pour continuer.", "Sitzung abgelaufen. Melde dich erneut an.", "La sesión ha caducado. Vuelve a iniciar sesión.", "セッションが切れました。もう一度サインインしてください。", "会话已过期。请重新登录以继续。", "連線階段已過期。請重新登入以繼續。"];
    HIDE_PASSWORD: ["Hide password", "Masquer le mot de passe", "Passwort ausblenden", "Ocultar contraseña", "パスワードを隠す", "隐藏密码", "隱藏密碼"];
    SHOW_PASSWORD: ["Show password", "Afficher le mot de passe", "Passwort anzeigen", "Mostrar contraseña", "パスワードを表示", "显示密码", "顯示密碼"];
    CONTINUE: ["Continue", "Continuer", "Weiter", "Continuar", "続ける", "继续", "繼續"];
    BACK: ["Back", "Retour", "Zurück", "Atrás", "戻る", "返回", "返回"];
    DEMO: ["Offline Demo", "Démo hors ligne", "Offline-Demo", "Demo sin conexión", "オフラインデモ", "离线演示", "離線示範"];
    SIGN_IN: ["Sign In", "Se connecter", "Anmelden", "Iniciar sesión", "サインイン", "登录", "登入"];
    SWITCH: ["Sign in to a different Apple Music account.", "Connectez-vous à un autre compte Apple Music.", "Melde dich mit einem anderen Apple Music-Account an.", "Inicia sesión en otra cuenta de Apple Music.", "別の Apple Music アカウントでサインインしてください。", "登录其他 Apple Music 账户。", "登入其他 Apple Music 帳號。"];
    FIX_PATHS: ["The configured Apple Music helper or runtime folder wasn't found. Update the paths below.", "Auxiliaire ou moteur introuvable. Vérifiez les chemins.", "Hilfsprogramm oder Laufzeitordner fehlt. Prüfe die Pfade.", "No se encontró el auxiliar o el motor. Revisa las rutas.", "ヘルパーまたはランタイムが見つかりません。パスを更新してください。", "找不到辅助程序或运行时文件夹。请更新路径。", "找不到輔助程式或執行環境檔案夾。請更新路徑。"];
    REFRESH_PROFILE: ["Your saved Apple Music profile needs to be refreshed. Sign in again.", "Reconnectez-vous pour actualiser votre profil Apple Music.", "Melde dich erneut an, um dein Apple Music-Profil zu aktualisieren.", "Vuelve a iniciar sesión para actualizar tu perfil de Apple Music.", "Apple Music のプロファイルを更新するため、もう一度サインインしてください。", "请重新登录以更新 Apple Music 个人资料。", "請重新登入以更新 Apple Music 個人檔案。"];
    STARTING: ["Starting Apple Music helper...", "Démarrage de l’auxiliaire Apple Music…", "Apple Music-Hilfsprogramm startet…", "Iniciando el auxiliar de Apple Music…", "Apple Music ヘルパーを起動中…", "正在启动 Apple Music 辅助程序…", "正在啟動 Apple Music 輔助程式…"];
    SIGNING_IN: ["Signing in with Apple...", "Connexion auprès d’Apple…", "Anmeldung bei Apple…", "Iniciando sesión con Apple…", "Apple にサインイン中…", "正在登录 Apple…", "正在登入 Apple…"];
    WAITING: ["Waiting for verification code...", "En attente du code de validation…", "Warten auf den Bestätigungscode…", "Esperando el código de verificación…", "確認コードを待機中…", "正在等待验证码…", "正在等待驗證碼…"];
    VERIFYING: ["Verifying six-digit code...", "Vérification du code à six chiffres…", "Sechsstelliger Code wird geprüft…", "Verificando el código de seis dígitos…", "6桁のコードを確認中…", "正在验证 6 位验证码…", "正在驗證 6 位數驗證碼…"];
    SECURING: ["Securing playback session...", "Sécurisation de la lecture…", "Wiedergabesitzung wird gesichert…", "Protegiendo la sesión de reproducción…", "再生セッションを保護中…", "正在保护播放会话…", "正在保護播放連線階段…"];
    TOKENS: ["Loading Apple Music tokens...", "Chargement des jetons Apple Music…", "Apple Music-Tokens werden geladen…", "Cargando credenciales de Apple Music…", "Apple Music トークンを読み込み中…", "正在加载 Apple Music 令牌…", "正在載入 Apple Music 權杖…"];
    SAVING: ["Saving subscriber profile...", "Enregistrement du profil d’abonné…", "Aboprofil wird gespeichert…", "Guardando el perfil de suscriptor…", "登録者プロファイルを保存中…", "正在保存订阅者个人资料…", "正在儲存訂閱者個人檔案…"];
    OFFLINE: ["Couldn't reach Apple. Check your internet connection and try again.", "Apple est inaccessible. Vérifiez votre connexion et réessayez.", "Apple ist nicht erreichbar. Prüfe deine Internetverbindung und versuche es erneut.", "No se pudo contactar con Apple. Comprueba la conexión y vuelve a intentarlo.", "Apple に接続できません。インターネット接続を確認してやり直してください。", "无法连接 Apple。请检查网络连接并重试。", "無法連接 Apple。請檢查網路連線並再試一次。"];
    LOCKED: ["Apple locked this account. Unlock it at appleid.apple.com before retrying.", "Apple a verrouillé ce compte. Déverrouillez-le sur appleid.apple.com.", "Apple hat den Account gesperrt. Entsperre ihn auf appleid.apple.com.", "Apple bloqueó esta cuenta. Desbloquéala en appleid.apple.com.", "アカウントがロックされています。appleid.apple.com で解除してください。", "Apple 已锁定此账户。请前往 appleid.apple.com 解锁。", "Apple 已鎖定此帳號。請前往 appleid.apple.com 解鎖。"];
    TERMS: ["Accept Apple's updated Media Services terms before retrying.", "Acceptez les nouvelles conditions des services multimédias Apple, puis réessayez.", "Akzeptiere zuerst die neuen Bedingungen für Apple-Mediendienste.", "Acepta las condiciones actualizadas de los servicios multimedia de Apple y vuelve a intentarlo.", "Apple メディアサービスの新しい利用規約に同意してからやり直してください。", "请先接受更新后的 Apple 媒体服务条款，再重试。", "請先接受更新後的 Apple 媒體服務條款，再試一次。"];
    REJECTED: ["The verification code wasn't accepted. Sign in again to request a new code.", "Code refusé. Reconnectez-vous pour obtenir un nouveau code.", "Code abgelehnt. Melde dich erneut an, um einen neuen Code anzufordern.", "Código rechazado. Vuelve a iniciar sesión para solicitar otro.", "確認コードが拒否されました。もう一度サインインして新しいコードを取得してください。", "验证码未被接受。请重新登录以获取新验证码。", "驗證碼未獲接受。請重新登入以取得新的驗證碼。"];
    BAD_CREDENTIALS: ["Apple rejected your email or password. Check both and try again.", "Adresse e-mail ou mot de passe refusé. Vérifiez les deux et réessayez.", "E-Mail-Adresse oder Passwort abgelehnt. Prüfe beide Angaben und versuche es erneut.", "Apple rechazó el correo o la contraseña. Comprueba ambos e inténtalo de nuevo.", "メールアドレスまたはパスワードが違います。両方を確認してやり直してください。", "Apple 拒绝了电子邮件地址或密码。请检查后重试。", "Apple 拒絕了電子郵件地址或密碼。請檢查後再試一次。"];
    VERIFY_ACCOUNT: ["Apple couldn't verify this account. Check your Apple ID, password, and active Apple Music subscription.", "Vérifiez votre adresse e-mail, votre mot de passe et votre abonnement Apple Music.", "Prüfe E-Mail-Adresse, Passwort und aktives Apple Music-Abo.", "Comprueba tu correo, contraseña y suscripción activa a Apple Music.", "メールアドレス、パスワード、Apple Music の登録状況を確認してください。", "请检查电子邮件地址、密码及 Apple Music 订阅状态。", "請檢查電子郵件地址、密碼及 Apple Music 訂閱狀態。"];
    EXECUTABLE: ["Choose an executable Apple Music helper.", "Choisissez un auxiliaire Apple Music exécutable.", "Wähle ein ausführbares Apple Music-Hilfsprogramm.", "Elige un auxiliar de Apple Music ejecutable.", "実行可能な Apple Music ヘルパーを選んでください。", "请选择可执行的 Apple Music 辅助程序。", "請選擇可執行的 Apple Music 輔助程式。"];
    PROFILE_INVALID: ["Choose an empty folder or an existing Apple Music profile.", "Choisissez un dossier vide ou un profil Apple Music existant.", "Wähle einen leeren Ordner oder ein vorhandenes Apple Music-Profil.", "Elige una carpeta vacía o un perfil de Apple Music existente.", "空のフォルダか既存の Apple Music プロファイルを選んでください。", "请选择空文件夹或现有 Apple Music 个人资料。", "請選擇空白檔案夾或現有的 Apple Music 個人檔案。"];
    TIMEOUT: ["Apple Music sign-in timed out", "Délai de connexion dépassé. Réessayez.", "Zeitüberschreitung bei der Anmeldung. Versuche es erneut.", "Se agotó el tiempo de inicio de sesión. Inténtalo de nuevo.", "サインインがタイムアウトしました。やり直してください。", "登录超时。请重试。", "登入逾時。請再試一次。"];
    CANCELED: ["Apple Music sign-in canceled", "Connexion à Apple Music annulée.", "Anmeldung bei Apple Music abgebrochen.", "Inicio de sesión cancelado.", "サインインをキャンセルしました。", "已取消登录。", "已取消登入。"];
    STALE: ["The saved account changed in another window. Reopen Cortland.", "Compte modifié dans une autre fenêtre. Rouvrez Cortland.", "Ein anderes Fenster hat den Account geändert. Öffne Cortland erneut.", "Otra ventana cambió la cuenta. Vuelve a abrir Cortland.", "別のウインドウでアカウントが変更されました。Cortland を開き直してください。", "另一窗口已更改账户，请重新打开 Cortland。", "其他視窗已更改帳號，請重新開啟 Cortland。"];
    BUSY: ["Another Cortland window is changing accounts. Finish there and try again.", "Terminez le changement de compte dans l’autre fenêtre, puis réessayez.", "Schließe den Accountwechsel im anderen Fenster ab und versuche es erneut.", "Termina de cambiar de cuenta en la otra ventana y vuelve a intentarlo.", "別のウインドウでアカウントの切り替えを完了してからやり直してください。", "请先在另一窗口完成账户切换，然后重试。", "請先在其他視窗完成帳號切換，再試一次。"];
    DIFFERENT: ["Use a different profile folder for another Apple Account.", "Choisissez un autre dossier de profil pour ce compte Apple.", "Verwende für einen anderen Apple Account einen anderen Profilordner.", "Usa otra carpeta de perfil para una cuenta de Apple diferente.", "別の Apple Account には別のプロファイルフォルダを使ってください。", "请为其他 Apple 账户使用不同的个人资料文件夹。", "請為其他 Apple 帳號使用不同的個人檔案資料夾。"];
    HELPER_FAILED: ["Could not start the Apple Music sign-in helper", "Impossible de lancer l’auxiliaire. Vérifiez les chemins du moteur.", "Hilfsprogramm startet nicht. Prüfe die Laufzeitpfade.", "No se pudo iniciar el auxiliar. Revisa las rutas del motor.", "ヘルパーを起動できません。パスを確認してください。", "无法启动辅助程序。请检查运行时路径。", "無法啟動輔助程式。請檢查執行環境路徑。"];
    SAVE_FAILED: ["Could not save the authenticated profile", "Impossible d’enregistrer le profil. Vérifiez les droits d’écriture.", "Profil konnte nicht gespeichert werden. Prüfe die Schreibrechte.", "No se pudo guardar el perfil. Revisa los permisos de escritura.", "プロファイルを保存できません。書き込み権限を確認してください。", "无法保存个人资料。请检查写入权限。", "無法儲存個人檔案。請檢查寫入權限。"];
    PRESERVE_FAILED: ["Could not preserve the saved playback session. The old profile is unchanged.", "Impossible de conserver la lecture. Le profil précédent reste intact.", "Wiedergabe konnte nicht übernommen werden. Das alte Profil bleibt erhalten.", "No se pudo conservar la sesión de reproducción. El perfil anterior sigue intacto.", "再生状態を引き継げません。以前のプロファイルは変更されていません。", "无法保留播放会话。旧个人资料未更改。", "無法保留播放連線階段。舊個人檔案未更改。"];
    DEMO_FAILED: ["Could not open the offline demo.", "Impossible d’ouvrir la démo hors ligne.", "Offline-Demo konnte nicht geöffnet werden.", "No se pudo abrir la demo sin conexión.", "オフラインデモを開けませんでした。", "无法打开离线演示。", "無法開啟離線示範。"];
}

// The audio helper reports fixed English messages through CoreError. Never
// pattern-match substrings of server data, usernames or filesystem paths.
pub fn native_message(message: &str) -> Option<&'static str> {
    let label = match message {
        "That code was rejected. Enter the new six-digit code." => RETRY,
        "Apple Music verification expired" => EXPIRED,
        "Enter a six-digit Apple verification code" => CODE_REQUIRED,
        "Apple Music helper timed out while saving the profile" => TIMEOUT,
        "Could not update the existing profile"
        | "Could not replace the existing profile"
        | "Could not restrict access to the new profile"
        | "Could not create the staging profile directory"
        | "Could not create the parent folder for the profile" => SAVE_FAILED,
        "Choose a profile directory inside an existing folder" => PROFILE_INVALID,
        "Apple Music sign-in pipe closed"
        | "Could not read Apple Music helper status"
        | "Apple Music helper failed to finish sign-in"
        | "Apple Music helper exited during sign-in" => HELPER_FAILED,
        _ => [
            STARTING,
            SIGNING_IN,
            WAITING,
            VERIFYING,
            SECURING,
            TOKENS,
            SAVING,
            OFFLINE,
            LOCKED,
            TERMS,
            REJECTED,
            BAD_CREDENTIALS,
            VERIFY_ACCOUNT,
            EXECUTABLE,
            PROFILE_INVALID,
            TIMEOUT,
            CANCELED,
            STALE,
            BUSY,
            DIFFERENT,
            HELPER_FAILED,
            SAVE_FAILED,
            PRESERVE_FAILED,
        ]
        .into_iter()
        .find(|label| label.0[0] == message)?,
    };
    Some(label.text())
}
