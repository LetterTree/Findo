//! Tauri 宿主负责窗口、托盘、系统启动与生命周期，并在同一等待循环内安排提醒和检查点。

use std::path::{Path, PathBuf};
#[cfg(debug_assertions)]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::Connection;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, RunEvent, WebviewWindow, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tokio::sync::Notify;

use crate::timer::{self, TimerSnapshot, TimerStatus};
use crate::{db, AppError, AppResult};

const PLATFORM_MAIN: &str = "main";
const PLATFORM_CONFIRMATION: &str = "confirmation";
const PLATFORM_TRAY: &str = "finedo";
const PLATFORM_CHANGED_EVENT: &str = "finedo:changed";
const PLATFORM_MODE_EVENT: &str = "finedo:confirmation-mode";
const PLATFORM_CONFIRMATION_CLOSE_EVENT: &str = "finedo:confirmation-close-requested";
const PLATFORM_CHECKPOINT_SECONDS: i64 = 60;
#[cfg(debug_assertions)]
const PLATFORM_TEST_IDENTIFIER: &str = "app.finedo.desktop.smoke";

/// 由同一个宿主持有数据库与当前确认窗的模式。
pub(crate) struct Host {
    db: Mutex<Connection>,
    db_path: PathBuf,
    confirmation_entry: Mutex<Option<String>>,
    timer_changed: Notify,
    #[cfg(debug_assertions)]
    test_autostart: Option<AtomicBool>,
}

impl Host {
    /// 原子地串行执行存储动作。调用者出锁后再操作窗口或发送事件。
    pub(crate) fn with_db<T>(
        &self,
        operation: impl FnOnce(&mut Connection) -> AppResult<T>,
    ) -> AppResult<T> {
        operation(&mut *platform_lock(&self.db)?)
    }

    /// 提供已打开的数据库路径，供导出建立同一数据库上的独立连接。
    pub(crate) fn database_path(&self) -> &Path {
        &self.db_path
    }

    /// 当前确认窗目标。隐藏窗提前挂载时也能重新查询宿主模式。
    pub(crate) fn confirmation_entry_id(&self) -> AppResult<Option<String>> {
        Ok(platform_lock(&self.confirmation_entry)?.clone())
    }

    /// 应用系统设置。数据库已提交的设置仍可在重启时重新读取。
    pub(crate) fn apply_preferences(
        &self,
        app: &AppHandle,
        always_on_top: bool,
        autostart: bool,
    ) -> AppResult<()> {
        platform_window(app, PLATFORM_CONFIRMATION)?
            .set_always_on_top(always_on_top)
            .map_err(|error| platform_error("WINDOW_ERROR", "无法设置确认窗置顶", error))?;
        if get_autostart(app)? != autostart {
            set_autostart(app, autostart)?;
        }
        Ok(())
    }

    /// 唤醒唯一调度器，并提示两个窗口刷新已提交的计时或设置。
    pub(crate) fn notify_timer_changed(&self, app: &AppHandle) {
        self.timer_changed.notify_one();
        platform_log_result(app.emit(PLATFORM_CHANGED_EVENT, ()));
    }
}

/// 提供 Unix 秒墙钟。睡眠、锁屏、重启都由时点差与已保存的区间处理。
pub(crate) fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// 显示已预建的确认窗。固定区间以其记录 ID 区分。
pub(crate) fn show_confirmation(app: &AppHandle, entry_id: Option<&str>) -> AppResult<()> {
    let window = platform_window(app, PLATFORM_CONFIRMATION)?;
    let host = app.state::<Host>();
    let mode = entry_id.map(str::to_owned);
    *platform_lock(&host.confirmation_entry)? = mode.clone();
    platform_log_result(app.emit_to(PLATFORM_CONFIRMATION, PLATFORM_MODE_EVENT, mode));
    platform_show_window(&window)
}

/// 手动调出当前确认时先保留占用同一窗口的固定补标。
pub(crate) fn show_live_confirmation(app: &AppHandle) -> AppResult<()> {
    let entry_id = app.state::<Host>().confirmation_entry_id()?;
    show_confirmation(app, entry_id.as_deref())
}

/// 在业务事务结束后隐藏确认窗并释放固定补标占用。
pub(crate) fn hide_confirmation(app: &AppHandle) -> AppResult<()> {
    let window = platform_window(app, PLATFORM_CONFIRMATION)?;
    window
        .hide()
        .map_err(|error| platform_error("WINDOW_ERROR", "无法隐藏确认窗", error))?;
    let host = app.state::<Host>();
    *platform_lock(&host.confirmation_entry)? = None;
    host.timer_changed.notify_one();
    Ok(())
}

/// 暂离按同一个计时用例顺延；界面尚未加载时使用已有草稿及当前活动段。
pub(crate) fn dismiss_confirmation(
    app: &AppHandle,
    active_segment_id: Option<&str>,
    edits: Option<&timer::ConfirmationEdits>,
) -> AppResult<TimerSnapshot> {
    let host = app.state::<Host>();
    let dismissed = host.with_db(|connection| {
        let dismissed_at = now();
        if let Some(id) = active_segment_id {
            return timer::dismiss(connection, dismissed_at, id, edits);
        }
        let snapshot = timer::snapshot(connection, dismissed_at)?;
        match snapshot.active_segment_id.as_deref() {
            Some(id) => timer::dismiss(connection, dismissed_at, id, None),
            None => Ok(snapshot),
        }
    })?;
    platform_log_result(hide_confirmation(app));
    host.notify_timer_changed(app);
    Ok(dismissed)
}

/// 查询自启状态，烟测只读取进程内模拟值。
pub(crate) fn get_autostart(app: &AppHandle) -> AppResult<bool> {
    #[cfg(debug_assertions)]
    if let Some(enabled) = &app.state::<Host>().test_autostart {
        return Ok(enabled.load(Ordering::Relaxed));
    }
    app.autolaunch()
        .is_enabled()
        .map_err(|error| platform_error("AUTOSTART_ERROR", "无法读取开机自启", error))
}

/// 修改自启状态，烟测只更新进程内模拟值。
pub(crate) fn set_autostart(app: &AppHandle, enabled: bool) -> AppResult<()> {
    #[cfg(debug_assertions)]
    if let Some(setting) = &app.state::<Host>().test_autostart {
        setting.store(enabled, Ordering::Relaxed);
        return Ok(());
    }
    let startup = app.autolaunch();
    let result = if enabled {
        startup.enable()
    } else {
        startup.disable()
    };
    result.map_err(|error| platform_error("AUTOSTART_ERROR", "无法修改开机自启", error))
}

/// 注册插件和宿主驱动。前端命令注册由入口负责提供。
pub(crate) fn run<H>(invoke_handler: H)
where
    H: Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static,
{
    let startup_at = now();
    let context = tauri::generate_context!();
    #[cfg(debug_assertions)]
    let (context, is_test) = match platform_apply_test_profile(context) {
        Ok(profile) => profile,
        Err(error) => {
            eprintln!("FineDO 启动失败: {error}");
            return;
        }
    };
    #[cfg(not(debug_assertions))]
    let is_test = false;

    let builder =
        tauri::Builder::default().plugin(tauri_plugin_single_instance::init(|app, args, _| {
            if !args.iter().any(|arg| arg == "--autostart") {
                platform_log_result(platform_open_existing(app));
            }
        }));
    let builder = if is_test {
        builder
    } else {
        // 沿用改名前的自启项名称，让新版设置仍读写旧版登记的同一个入口。
        builder.plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("FineDO")
                .arg("--autostart")
                .build(),
        )
    };
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(invoke_handler)
        .setup(move |app| {
            platform_setup(app, startup_at, is_test)?;
            Ok(())
        })
        .build(context);

    let app = match app {
        Ok(app) => app,
        Err(error) => {
            eprintln!("FineDO 启动失败: {error}");
            return;
        }
    };
    app.run(|app, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            if let Err(error) = platform_shutdown(app, now()) {
                eprintln!("FineDO 无法结算退出: {error}");
                api.prevent_exit();
                platform_log_result(app.emit("finedo:platform-error", error));
            }
        }
    });
}

/// 在创建窗口与注册插件前，为原生烟测隔离应用目录和单实例标识。
#[cfg(debug_assertions)]
fn platform_apply_test_profile(
    mut context: tauri::Context<tauri::Wry>,
) -> AppResult<(tauri::Context<tauri::Wry>, bool)> {
    let Some(directory) = std::env::var_os("FINEDO_TEST_DATA_DIR").map(PathBuf::from) else {
        return Ok((context, false));
    };
    if !directory.is_absolute() || directory.file_name().is_none() {
        return Err(platform_error(
            "STORAGE_ERROR",
            "FINEDO_TEST_DATA_DIR 需要指向独立临时目录的绝对路径",
            "测试目录无效",
        ));
    }
    std::fs::create_dir_all(&directory)
        .map_err(|error| platform_error("STORAGE_ERROR", "无法创建烟测数据目录", error))?;
    let config = context.config_mut();
    config.identifier = PLATFORM_TEST_IDENTIFIER.into();
    config.app.app_directories_override = Some(tauri::utils::config::AppDirectoriesOverride::Root(
        directory,
    ));
    Ok((context, true))
}

/// 恢复存储和宿主服务。窗口失败时始终保留可以再次操作的入口。
fn platform_setup(app: &mut App, startup_at: i64, is_test: bool) -> AppResult<()> {
    let handle = app.handle();
    let data_dir = handle
        .path()
        .app_data_dir()
        .map_err(|error| platform_error("STORAGE_ERROR", "无法定位数据目录", error))?;
    std::fs::create_dir_all(&data_dir)
        .map_err(|error| platform_error("STORAGE_ERROR", "无法创建数据目录", error))?;
    let db_path = data_dir.join("finedo.sqlite3");
    let connection = db::open(&db_path)?;
    let settings = db::settings_get(&connection)?;
    app.manage(Host {
        db: Mutex::new(connection),
        db_path,
        confirmation_entry: Mutex::new(None),
        timer_changed: Notify::new(),
        #[cfg(debug_assertions)]
        test_autostart: is_test.then(|| AtomicBool::new(true)),
    });
    let host = handle.state::<Host>();
    host.with_db(|connection| {
        db::task_archive_expired(connection, startup_at)?;
        timer::startup(connection, startup_at)
    })?;

    let main = platform_window(handle, PLATFORM_MAIN)?;
    let confirmation = platform_window(handle, PLATFORM_CONFIRMATION)?;
    platform_log_result(confirmation.set_always_on_top(settings.always_on_top));
    platform_bind_windows(&main, &confirmation);
    #[cfg(windows)]
    {
        // 确认窗口保留系统标题栏，在显示前与页面顶部同色。
        platform_log_result(platform_windows::set_caption_theme(&confirmation));
        platform_log_result(platform_windows::bind(&main));
    }

    // 新安装在首次引导确认后设置自启，这里仅补齐已引导的旧数据。
    if !is_test
        && settings.onboarding_completed_at.is_some()
        && settings.autostart_initialized_at.is_none()
    {
        platform_log_result(set_autostart(handle, true).and_then(|()| {
            host.with_db(|connection| db::settings_mark_autostart_initialized(connection, now()))
        }));
    }

    let tray = platform_register_tray(handle).ok();
    let started_in_background = std::env::args().any(|arg| arg == "--autostart");
    if !started_in_background || tray.is_none() {
        platform_log_result(platform_show_window(&main));
    }
    tauri::async_runtime::spawn(platform_schedule(handle.clone(), tray));
    Ok(())
}

/// 主窗为原生系统消息保留句柄。关闭确认窗时仍以宿主用例更新提醒。
fn platform_bind_windows(main: &WebviewWindow, confirmation: &WebviewWindow) {
    let main_window = main.clone();
    main.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            platform_log_result(platform_close_main(&main_window));
        }
        WindowEvent::Focused(true) => platform_wake_scheduler(main_window.app_handle()),
        _ => {}
    });

    let confirmation_window = confirmation.clone();
    confirmation.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            platform_log_result(platform_close_confirmation(&confirmation_window));
        }
        WindowEvent::Focused(true) => platform_wake_scheduler(confirmation_window.app_handle()),
        _ => {}
    });
}

/// 主窗关闭时读取最新驻留设置。托盘无法使用时走同一正式退出路径。
fn platform_close_main(window: &WebviewWindow) -> AppResult<()> {
    let app = window.app_handle();
    if app.tray_by_id(PLATFORM_TRAY).is_some() {
        let settings = app
            .state::<Host>()
            .with_db(|connection| db::settings_get(connection))?;
        if settings.tray_resident {
            return window
                .hide()
                .map_err(|error| platform_error("WINDOW_ERROR", "无法隐藏主窗口", error));
        }
    }
    app.exit(0);
    Ok(())
}

/// 保存三个会随计时快照变化的菜单项句柄。
struct PlatformTray {
    confirm: MenuItem<tauri::Wry>,
    pause: MenuItem<tauri::Wry>,
    resume: MenuItem<tauri::Wry>,
}

/// 托盘动作与前端共用原子计时用例。
fn platform_register_tray(app: &AppHandle) -> AppResult<PlatformTray> {
    let menu =
        Menu::new(app).map_err(|error| platform_error("TRAY_ERROR", "无法创建托盘菜单", error))?;
    let add_item = |id, text| {
        let item = MenuItem::with_id(app, id, text, true, None::<&str>)?;
        menu.append(&item)?;
        Ok::<_, tauri::Error>(item)
    };
    let tray = (|| {
        add_item("open", "打开 Findo")?;
        let confirm = add_item("confirm", "立即确认")?;
        let pause = add_item("pause", "暂停计时")?;
        let resume = add_item("resume", "继续计时")?;
        add_item("backfill", "快速补录")?;
        add_item("exit", "退出 Findo")?;
        Ok::<_, tauri::Error>(PlatformTray {
            confirm,
            pause,
            resume,
        })
    })()
    .map_err(|error| platform_error("TRAY_ERROR", "无法创建托盘菜单项", error))?;

    let mut builder = TrayIconBuilder::with_id(PLATFORM_TRAY)
        .menu(&menu)
        // 左键由应用打开主窗，右键保留系统菜单。
        .show_menu_on_left_click(false)
        .tooltip("Findo")
        .on_menu_event(|app, event| {
            platform_log_result(platform_handle_menu(app, event.id.as_ref()))
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                platform_log_result(
                    platform_window(app, PLATFORM_MAIN)
                        .and_then(|window| platform_show_window(&window)),
                );
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder
        .build(app)
        .map_err(|error| platform_error("TRAY_ERROR", "无法创建系统托盘", error))?;
    Ok(tray)
}

/// 执行用户选择的托盘动作。
fn platform_handle_menu(app: &AppHandle, action: &str) -> AppResult<()> {
    let host = app.state::<Host>();
    match action {
        "open" => platform_show_window(&platform_window(app, PLATFORM_MAIN)?),
        "confirm" => {
            host.with_db(|connection| timer::confirm_now(connection, now()))?;
            host.notify_timer_changed(app);
            show_live_confirmation(app)
        }
        "pause" => {
            let result = host.with_db(|connection| timer::pause(connection, now()))?;
            let window_result = match result.entry_id.as_deref() {
                Some(entry_id) => show_confirmation(app, Some(entry_id)),
                None if host.confirmation_entry_id()?.is_none() => hide_confirmation(app),
                None => Ok(()),
            };
            host.notify_timer_changed(app);
            window_result
        }
        "resume" => {
            host.with_db(|connection| timer::resume(connection, now()))?;
            host.notify_timer_changed(app);
            Ok(())
        }
        "backfill" => {
            let main = platform_window(app, PLATFORM_MAIN)?;
            platform_show_window(&main)?;
            app.emit_to(PLATFORM_MAIN, "finedo:quick-backfill", ())
                .map_err(|error| platform_error("WINDOW_ERROR", "无法打开快速补录", error))
        }
        "exit" => {
            app.exit(0);
            Ok(())
        }
        _ => Ok(()),
    }
}

/// 复用已有确认窗或主窗，避免第二个进程进入业务初始化。
fn platform_open_existing(app: &AppHandle) -> AppResult<()> {
    if let Some(host) = app.try_state::<Host>() {
        let snapshot = host.with_db(|connection| timer::snapshot(connection, now()))?;
        if snapshot.status == TimerStatus::WaitingConfirmation
            || host.confirmation_entry_id()?.is_some()
        {
            let entry_id = host.confirmation_entry_id()?;
            return show_confirmation(app, entry_id.as_deref());
        }
    }
    platform_show_window(&platform_window(app, PLATFORM_MAIN)?)
}

/// 将原生关窗交给本窗的编辑器保存；前端暂未接手时由宿主使用已落盘草稿。
fn platform_close_confirmation(window: &WebviewWindow) -> AppResult<()> {
    let app = window.app_handle();
    let host = app.state::<Host>();
    if host.confirmation_entry_id()?.is_some() {
        return hide_confirmation(app);
    }

    // dispatchEvent 返回 false 表示编辑器已接手，这个回执可区分未加载的界面。
    let dispatch = format!(
        "window.dispatchEvent(new Event('{PLATFORM_CONFIRMATION_CLOSE_EVENT}', {{ cancelable: true }}))"
    );
    let handle = app.clone();
    let result = window.eval_with_callback(dispatch, move |result| {
        if result != "false" {
            platform_log_result(platform_dismiss_without_editor(&handle));
        }
    });
    if let Err(error) = result {
        eprintln!("FineDO 无法交接确认窗关闭请求: {error}");
        return platform_dismiss_without_editor(app);
    }
    Ok(())
}

/// 回执异步返回时，仅暂离仍可见的活动确认窗。
fn platform_dismiss_without_editor(app: &AppHandle) -> AppResult<()> {
    if app.state::<Host>().confirmation_entry_id()?.is_some() {
        return Ok(());
    }
    let window = platform_window(app, PLATFORM_CONFIRMATION)?;
    if !window
        .is_visible()
        .map_err(|error| platform_error("WINDOW_ERROR", "无法读取确认窗状态", error))?
    {
        return Ok(());
    }
    dismiss_confirmation(app, None, None).map(|_| ())
}

/// 结算正常退出，调用方使用宿主首次确认离开的时刻。
fn platform_shutdown(app: &AppHandle, ended_at: i64) -> AppResult<()> {
    if let Some(host) = app.try_state::<Host>() {
        host.with_db(|connection| timer::shutdown(connection, ended_at))?;
        host.timer_changed.notify_one();
    }
    Ok(())
}

/// 在现有运行时等待下一个计时事件，休眠和前台变化可随时唤醒等待。
async fn platform_schedule(app: AppHandle, tray: Option<PlatformTray>) {
    let host = app.state::<Host>();
    let mut previous_status = None;
    loop {
        let wait = match host.with_db(|connection| platform_reconcile(connection, now())) {
            Ok(snapshot) => {
                if previous_status != Some(snapshot.status) {
                    if let Some(tray) = &tray {
                        platform_update_tray(tray, snapshot.status);
                    }
                    previous_status = Some(snapshot.status);
                }
                if snapshot.status == TimerStatus::WaitingConfirmation {
                    platform_queue_due_confirmation(&app);
                }
                platform_next_wait(&snapshot)
            }
            Err(error) => {
                eprintln!("FineDO 调度重查失败: {error}");
                Some(Duration::from_secs(PLATFORM_CHECKPOINT_SECONDS as u64))
            }
        };
        match wait {
            Some(duration) => {
                tokio::select! {
                    _ = host.timer_changed.notified() => {},
                    _ = tokio::time::sleep(duration) => {},
                }
            }
            None => host.timer_changed.notified().await,
        }
    }
}

/// 菜单仅在计时状态切换后刷新，暂停时保留继续入口。
fn platform_update_tray(tray: &PlatformTray, status: TimerStatus) {
    let active = matches!(
        status,
        TimerStatus::Running | TimerStatus::WaitingConfirmation
    );
    let confirm_text = if status == TimerStatus::WaitingConfirmation {
        "打开待确认"
    } else {
        "立即确认"
    };
    platform_log_result(tray.confirm.set_text(confirm_text));
    platform_log_result(tray.confirm.set_enabled(active));
    platform_log_result(tray.pause.set_enabled(active));
    platform_log_result(tray.resume.set_enabled(status == TimerStatus::Paused));
}

/// 读取快照，及时推进活动段检查点并返回本轮调度依据。
fn platform_reconcile(connection: &mut Connection, timestamp: i64) -> AppResult<TimerSnapshot> {
    let mut snapshot = timer::snapshot(connection, timestamp)?;
    if snapshot.checkpoint_at.is_some_and(|checkpoint| {
        timestamp.saturating_sub(checkpoint) >= PLATFORM_CHECKPOINT_SECONDS
    }) {
        timer::checkpoint(connection, timestamp)?;
        snapshot = timer::snapshot(connection, timestamp)?;
    }
    Ok(snapshot)
}

/// 从数据库快照推导下一次等待。已经到期的提醒等窗口、会话或下一次检查点重查。
fn platform_next_wait(snapshot: &TimerSnapshot) -> Option<Duration> {
    let checkpoint_at = snapshot.checkpoint_at?;
    let checkpoint_after = checkpoint_at
        .saturating_add(PLATFORM_CHECKPOINT_SECONDS)
        .saturating_sub(snapshot.now)
        .clamp(1, PLATFORM_CHECKPOINT_SECONDS);
    let seconds = match snapshot
        .reminder_at
        .filter(|deadline| *deadline > snapshot.now)
    {
        Some(deadline) => deadline.saturating_sub(snapshot.now).min(checkpoint_after),
        None => checkpoint_after,
    };
    Some(Duration::from_secs(seconds as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 提醒和检查点应共用同一截止时间，已到期的提醒不能让宿主反复空转。
    #[test]
    fn platform_wait_uses_nearest_future_deadline() {
        let mut snapshot = TimerSnapshot {
            status: TimerStatus::Running,
            active_segment_id: Some("active".into()),
            started_at: Some(10),
            reminder_at: Some(40),
            checkpoint_at: Some(10),
            now: 20,
        };
        assert_eq!(platform_next_wait(&snapshot), Some(Duration::from_secs(20)));

        snapshot.reminder_at = Some(300);
        assert_eq!(platform_next_wait(&snapshot), Some(Duration::from_secs(50)));

        snapshot.status = TimerStatus::WaitingConfirmation;
        snapshot.reminder_at = Some(20);
        assert_eq!(platform_next_wait(&snapshot), Some(Duration::from_secs(50)));

        snapshot.now = 0;
        assert_eq!(platform_next_wait(&snapshot), Some(Duration::from_secs(20)));

        snapshot.status = TimerStatus::Paused;
        snapshot.checkpoint_at = None;
        snapshot.reminder_at = None;
        assert_eq!(platform_next_wait(&snapshot), None);
    }
}

/// 在原生事件循环重检提醒条件，确保旧的调度结果不会把已关闭的窗口抢回来。
fn platform_queue_due_confirmation(app: &AppHandle) {
    let handle = app.clone();
    platform_log_result(
        app.run_on_main_thread(move || platform_log_result(platform_show_if_due(&handle))),
    );
}

/// 安全桌面退出且确认窗空闲时，才允许展示当前段。
fn platform_show_if_due(app: &AppHandle) -> AppResult<()> {
    #[cfg(windows)]
    if !platform_windows::session_is_interactive() {
        return Ok(());
    }

    let window = platform_window(app, PLATFORM_CONFIRMATION)?;
    let visible = window
        .is_visible()
        .map_err(|error| platform_error("WINDOW_ERROR", "无法读取确认窗状态", error))?;
    if visible {
        return Ok(());
    }
    let host = app.state::<Host>();
    let snapshot = host.with_db(|connection| timer::snapshot(connection, now()))?;
    if snapshot.status == TimerStatus::WaitingConfirmation {
        show_confirmation(app, None)?;
        platform_log_result(app.emit(PLATFORM_CHANGED_EVENT, ()));
    }
    Ok(())
}

/// 查询两个预建窗口之一。
fn platform_window(app: &AppHandle, label: &str) -> AppResult<WebviewWindow> {
    app.get_webview_window(label)
        .ok_or_else(|| platform_error("WINDOW_ERROR", "Findo 窗口不可用", label))
}

/// 显示并尝试聚焦，焦点受到系统前台规则约束。
fn platform_show_window(window: &WebviewWindow) -> AppResult<()> {
    if window.is_minimized().unwrap_or(false) {
        platform_log_result(window.unminimize());
    }
    window
        .show()
        .map_err(|error| platform_error("WINDOW_ERROR", "无法显示 Findo 窗口", error))?;
    platform_log_result(window.set_focus());
    Ok(())
}

/// 从系统事件唤醒宿主调度。
fn platform_wake_scheduler(app: &AppHandle) {
    if let Some(host) = app.try_state::<Host>() {
        host.timer_changed.notify_one();
    }
}

/// 在统一位置取得宿主锁，并转换锁失效错误。
fn platform_lock<T>(mutex: &Mutex<T>) -> AppResult<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|error| platform_error("HOST_ERROR", "本地宿主暂不可用", error))
}

/// 将系统错误保留在日志，向前端返回稳定错误码与中文文案。
fn platform_error(code: &str, message: &str, error: impl std::fmt::Display) -> AppError {
    eprintln!("FineDO {message}: {error}");
    AppError::new(code, message)
}

/// 记录可安全降级的系统操作失败。
fn platform_log_result<T, E: std::fmt::Display>(result: Result<T, E>) {
    if let Err(error) = result {
        eprintln!("FineDO 平台操作失败: {error}");
    }
}

#[cfg(windows)]
mod platform_windows {
    //! 负责 Windows 原生窗框和窗口生命周期中的系统消息。

    use tauri::Manager;
    use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR};
    use windows_sys::Win32::System::RemoteDesktop::{
        WTSActive, WTSConnectState, WTSFreeMemory, WTSQuerySessionInformationW,
        WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION,
    };
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_READOBJECTS, UOI_NAME,
    };
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, SPI_GETHIGHCONTRAST,
        WM_ENDSESSION, WM_NCDESTROY, WM_POWERBROADCAST, WM_QUERYENDSESSION, WM_TIMECHANGE,
        WM_WTSSESSION_CHANGE,
    };

    use super::{
        now, platform_error, platform_log_result, platform_shutdown, platform_wake_scheduler,
        AppHandle, AppResult, WebviewWindow,
    };

    const PLATFORM_WINDOWS_SUBCLASS_ID: usize = 1;
    // COLORREF 使用 0x00BBGGRR，对应基础主题中的 --chrome 和 --ink。
    const PLATFORM_WINDOWS_CAPTION_COLOR: COLORREF = 0x00F3_EDF1;
    const PLATFORM_WINDOWS_CAPTION_TEXT_COLOR: COLORREF = 0x0047_2029;

    /// Windows 11 原生标题栏用应用配色，高对比度及不支持着色的系统保留原生默认值。
    pub(super) fn set_caption_theme(window: &WebviewWindow) -> AppResult<()> {
        if platform_windows_is_high_contrast() {
            return Ok(());
        }
        let hwnd = window
            .hwnd()
            .map_err(|error| platform_error("WINDOW_ERROR", "无法取得窗口句柄", error))?
            .0 as HWND;

        // 同时设定文本色，避免深色系统主题下标题文字失去对比度。
        for (attribute, color) in [
            (DWMWA_CAPTION_COLOR, PLATFORM_WINDOWS_CAPTION_COLOR),
            (DWMWA_TEXT_COLOR, PLATFORM_WINDOWS_CAPTION_TEXT_COLOR),
        ] {
            let result = unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    attribute as u32,
                    (&color as *const COLORREF).cast(),
                    std::mem::size_of_val(&color) as u32,
                )
            };
            if result < 0 {
                return Err(platform_error(
                    "WINDOW_ERROR",
                    "无法设置原生标题栏配色",
                    format_args!("HRESULT {result:#010X}"),
                ));
            }
        }
        Ok(())
    }

    /// 读取系统对比度，无法读取时保留系统默认标题栏配色。
    fn platform_windows_is_high_contrast() -> bool {
        let size = std::mem::size_of::<HIGHCONTRASTW>() as u32;
        let mut contrast = HIGHCONTRASTW {
            cbSize: size,
            ..Default::default()
        };
        let queried = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                size,
                (&mut contrast as *mut HIGHCONTRASTW).cast(),
                0,
            )
        };
        if queried == 0 {
            eprintln!("Findo 无法读取系统对比度: {}", std::io::Error::last_os_error());
            return true;
        }
        contrast.dwFlags & HCF_HIGHCONTRASTON != 0
    }

    /// 在 UI 线程注册回调，主窗口销毁时释放回调所持的宿主句柄。
    pub(super) fn bind(window: &WebviewWindow) -> AppResult<()> {
        let hwnd = window
            .hwnd()
            .map_err(|error| platform_error("WINDOW_ERROR", "无法取得主窗口句柄", error))?
            .0 as HWND;
        let context = Box::into_raw(Box::new(window.app_handle().clone()));

        // 只有子类注册成功才转移 context 所有权，WM_NCDESTROY 时释放。
        let registered = unsafe {
            SetWindowSubclass(
                hwnd,
                Some(platform_windows_callback),
                PLATFORM_WINDOWS_SUBCLASS_ID,
                context as usize,
            )
        };
        if registered == 0 {
            unsafe { drop(Box::from_raw(context)) };
            return Err(platform_error(
                "WINDOW_ERROR",
                "无法监听 Windows 生命周期",
                std::io::Error::last_os_error(),
            ));
        }
        if unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } == 0 {
            eprintln!(
                "FineDO 监听会话切换失败: {}",
                std::io::Error::last_os_error()
            );
        }
        Ok(())
    }

    /// 输入桌面切离 Default 时延后显示，避免将普通提醒抛给锁屏或安全桌面。
    pub(super) fn session_is_interactive() -> bool {
        if !platform_windows_session_is_active() {
            return false;
        }
        let desktop = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
        if desktop.is_null() {
            return false;
        }
        let mut name = [0_u16; 64];
        let mut needed = 0;
        let result = unsafe {
            let queried = GetUserObjectInformationW(
                desktop,
                UOI_NAME,
                name.as_mut_ptr().cast(),
                std::mem::size_of_val(&name) as u32,
                &mut needed,
            );
            CloseDesktop(desktop);
            queried
        };
        result != 0
            && String::from_utf16_lossy(
                &name[..name
                    .iter()
                    .position(|value| *value == 0)
                    .unwrap_or(name.len())],
            )
            .eq_ignore_ascii_case("Default")
    }

    /// 快速用户切换或断开远程桌面时，当前进程的会话可能已不在活动桌面。
    fn platform_windows_session_is_active() -> bool {
        let mut state = std::ptr::null_mut();
        let mut size = 0;
        let queried = unsafe {
            WTSQuerySessionInformationW(
                WTS_CURRENT_SERVER_HANDLE,
                WTS_CURRENT_SESSION,
                WTSConnectState,
                &mut state,
                &mut size,
            )
        };
        if queried == 0 {
            eprintln!(
                "FineDO 查询 Windows 会话失败: {}",
                std::io::Error::last_os_error()
            );
            return false;
        }
        if state.is_null() {
            return false;
        }
        unsafe {
            let is_active = size as usize >= std::mem::size_of::<i32>()
                && state.cast::<i32>().read_unaligned() == WTSActive;
            WTSFreeMemory(state.cast());
            is_active
        }
    }

    /// 屏幕与墙钟变化通知宿主重查。Windows 确认真正结束会话后同步尝试完成结算。
    unsafe extern "system" fn platform_windows_callback(
        hwnd: HWND,
        message: u32,
        word: WPARAM,
        param: LPARAM,
        subclass_id: usize,
        context: usize,
    ) -> LRESULT {
        let app_ptr = context as *mut AppHandle;
        match message {
            WM_QUERYENDSESSION => return 1,
            WM_ENDSESSION if word != 0 => {
                // 结束会话不能依赖稍后执行的异步任务，事务失败时由启动检查点恢复。
                platform_log_result(platform_shutdown(unsafe { &*app_ptr }, now()));
                return 0;
            }
            WM_POWERBROADCAST
                if word == PBT_APMRESUMEAUTOMATIC as usize
                    || word == PBT_APMRESUMESUSPEND as usize =>
            {
                platform_wake_scheduler(unsafe { &*app_ptr });
            }
            WM_WTSSESSION_CHANGE | WM_TIMECHANGE => platform_wake_scheduler(unsafe { &*app_ptr }),
            WM_NCDESTROY => unsafe {
                WTSUnRegisterSessionNotification(hwnd);
                RemoveWindowSubclass(hwnd, Some(platform_windows_callback), subclass_id);
                drop(Box::from_raw(app_ptr));
            },
            _ => {}
        }
        unsafe { DefSubclassProc(hwnd, message, word, param) }
    }
}
