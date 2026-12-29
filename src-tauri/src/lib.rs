use automation::AutomationState;
use battery::BatteryState;
use inverter::client::{SolarClient, SolarCredentials};
use inverter::watchpower::{WatchPowerClient, WatchPowerCredentials};
use inverter::InverterState;
use state::AppState;
use tauri::Manager;
use storage::{
    get_solar_password, load_app_settings, load_energy_config, load_remote_config,
};
use tracing_appender::non_blocking::WorkerGuard;

pub mod ai;
pub mod automation;
pub mod battery;
pub mod computer;
pub mod device_services;
#[cfg(feature = "e2e")]
pub mod e2e;
pub mod energy;
pub mod events;
pub mod geyser;
pub mod household;
pub mod inverter;
pub mod keep_awake;
pub mod logging;
#[cfg(target_os = "android")]
pub mod mobile;
pub mod notifications;
pub mod one_controller;
pub mod phone_alerts;
pub mod phone_questions;
pub mod quit;
pub mod remote;
pub mod resume;
pub mod scooter;
pub mod site;
pub mod state;
pub mod storage;
pub mod tuya;

/// Keeps the non-blocking file log writer alive for the life of the app —
/// dropping this stops flushing to `solar-hub.log`.
struct LogGuard(#[allow(dead_code)] WorkerGuard);

fn init_logging(log_dir: &std::path::Path) -> LogGuard {
    let _ = std::fs::create_dir_all(log_dir);
    let (non_blocking, guard) = tracing_appender::non_blocking(logging::file_writer(log_dir));
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(non_blocking);
    let stderr_layer = tracing_subscriber::fmt::layer().with_writer(std::io::stderr);
    use tracing_subscriber::layer::SubscriberExt as _;
    use tracing_subscriber::util::SubscriberInitExt as _;
    let filter = tracing_subscriber::filter::Targets::new()
        .with_default(tracing::Level::INFO)
        .with_target("btleplug", tracing::Level::WARN)
        .with_target(inverter::client::BATTERY_FIELDS_LOG_TARGET, tracing::Level::DEBUG);
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(stderr_layer)
        .try_init();
    LogGuard(guard)
}

fn solar_client(handle: &tauri::AppHandle) -> SolarClient {
    let settings = load_app_settings(handle);
    let password = match get_solar_password() {
        Ok(password) => password.unwrap_or_default(),
        Err(error) => {
            tracing::warn!("could not read the Solar password from the keychain at startup: {error}");
            String::new()
        }
    };
    SolarClient::new(SolarCredentials {
        user_id: settings.user_id.clone(),
        password,
        station_id: settings.station_id.clone(),
        device_id: settings.device_id.clone(),
        time_zone: settings.time_zone.clone(),
    })
}

fn start_logging(app: &tauri::App) -> tauri::AppHandle {
    let handle = app.handle().clone();
    let log_dir = handle
        .path()
        .app_log_dir()
        .unwrap_or_else(|_| std::env::temp_dir());
    let log_guard = init_logging(&log_dir);
    tracing::info!("solar-hub starting, logging to {}", log_dir.display());
    app.manage(log_guard);
    handle
}

const TIMED_STORE: &str = "timed-controls.json";

fn start_core(app: &tauri::App, handle: &tauri::AppHandle, records_root: std::path::PathBuf, mode: device_services::PhoneMode) -> (SolarClient, BatteryState) {
    let client = solar_client(handle);

    let inverter = InverterState::new(client.clone());
    let battery = BatteryState::new();
    let automation_config = storage::load_effective_automation_config(handle);
    let notifier = notifications::Notifier::new(handle.clone());
    notifier.set_enabled(automation_config.notifications_enabled);
    let history = automation::history::HistoryStore::new(records_root);
    let energy = energy::EnergyState::new(load_energy_config(handle), history.clone());
    let watchpower_energy = energy::watchpower::WatchPowerEnergy::new(handle, history.root().to_path_buf());
    let automation =
        AutomationState::new(automation_config, history, storage::load_saved_days(handle));
    match handle.path().app_data_dir() {
        Ok(dir) => automation.timed.open(dir.join(TIMED_STORE)),
        Err(error) => tracing::warn!("could not find where to keep the timed controls: {error}"),
    }
    let paused = mode.automation_paused();
    automation.mirroring_mac.store(paused, std::sync::atomic::Ordering::SeqCst);
    automation.phone_direct.store(mode == device_services::PhoneMode::Direct, std::sync::atomic::Ordering::SeqCst);
    match ai::provider_count(handle) {
        Ok(count) => automation.init_ai_providers(count),
        Err(error) => {
            tracing::warn!("could not read the AI providers at startup: {error}");
            ai::spawn_provider_retry(handle.clone(), automation.clone());
        }
    }
    if let Ok(mut appliances) = automation.appliances.try_lock() {
        *appliances = storage::load_appliances(handle);
    }
    let scooter = scooter::ScooterState::new();
    let site_weather = site::SiteWeather::new();

    app.manage(inverter.clone());
    app.manage(WatchPowerClient::new(WatchPowerCredentials::default()));
    app.manage(battery.clone());
    app.manage(automation.clone());
    app.manage(notifier.clone());
    app.manage(energy.clone());
    app.manage(watchpower_energy.clone());
    app.manage(scooter.clone());
    app.manage(site_weather.clone());
    app.manage(inverter::watchpower_history::WatchPowerHistory::new());
    app.manage(inverter::local::LocalLink::new());
    app.manage(device_services::DeviceServices::default());
    app.manage(quit::QuitGate::default());
    app.manage(AppState {
        inverter,
        battery: battery.clone(),
        automation: automation.clone(),
    });
    let tuya_secret = storage::get_tuya_secret().ok().flatten().unwrap_or_default();
    app.manage(tuya::TuyaState::new(storage::load_tuya_config(handle), tuya_secret));
    if !paused {
        app.state::<device_services::DeviceServices>().start(handle);
        battery::manager::spawn_reconnect_loop(battery.clone(), handle.clone());
    }
    automation::runner::spawn(automation, client.clone(), battery.clone(), scooter, notifier, site_weather, handle.clone());

    (client, battery)
}

#[cfg(not(target_os = "android"))]
fn commands() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool {
    tauri::generate_handler![
        battery::commands::scan_bms_devices,
        battery::commands::get_battery_state,
        battery::commands::get_battery_connection,
        battery::commands::connect_bms_device,
        battery::commands::disconnect_bms_device,
        battery::commands::reconnect_saved_bms,
        battery::commands::get_saved_bms_device,
        battery::commands::set_saved_bms_device,
        battery::commands::forget_saved_bms,
        battery::commands::get_battery_reading,
        battery::commands::get_battery_setup,
        battery::commands::set_battery_setup,
        battery::commands::test_battery_source,
        inverter::commands::get_inverter_snapshot,
        inverter::commands::get_inverter_settings,
        inverter::commands::set_output_priority,
        inverter::commands::set_charger_priority,
        inverter::commands::set_ac_input_range,
        inverter::commands::set_grid_feed_in,
        inverter::commands::set_smart_load,
        inverter::commands::set_low_battery_cutoff_voltage,
        inverter::commands::set_high_cutoff_voltage,
        inverter::commands::set_low_dc_cutoff_soc,
        inverter::commands::set_max_total_charge_current,
        inverter::commands::set_max_utility_charge_current,
        inverter::commands::get_device_details,
        inverter::commands::get_solar_settings,
        inverter::commands::update_solar_settings,
        inverter::commands::find_solar_devices,
        inverter::commands::fill_site_from_station,
        inverter::sources::get_sources,
        inverter::sources::get_watchpower_reading,
        inverter::local::get_local_status,
        inverter::local::get_local_history,
        inverter::local::save_local_settings,
        inverter::sources::get_watchpower_account,
        inverter::sources::save_watchpower_account,
        inverter::sources::set_watchpower_panel_watts,
        inverter::sources::get_watchpower_outlook,
        inverter::sources::get_watchpower_sun_loads,
        inverter::sources::get_watchpower_loads,
        inverter::sources::save_watchpower_load,
        inverter::sources::remove_watchpower_load,
        inverter::sources::mark_watchpower_load,
        inverter::sources::get_watchpower_appliances,
        inverter::sources::add_watchpower_appliance,
        inverter::sources::update_watchpower_appliance,
        inverter::sources::remove_watchpower_appliance,
        inverter::sources::find_watchpower_devices,
        inverter::sources::hide_watchpower_device,
        inverter::sources::show_watchpower_device,
        inverter::sources::remove_watchpower_account,
        inverter::sources::remove_solar_account,
        ai::commands::ai_providers_get,
        ai::commands::ai_providers_save,
        ai::commands::ai_providers_reorder,
        ai::commands::ai_provider_test,
        ai::commands::ai_provider_models,
        ai::commands::ai_automation_status,
        automation::commands::get_automation_status,
        automation::commands::get_automation_config,
        automation::commands::update_automation_config,
        automation::commands::get_geyser_topups,
        automation::commands::set_geyser_topups,
        automation::commands::get_geyser_boost,
        automation::commands::save_geyser_boost,
        automation::commands::resume_geyser,
        automation::commands::force_automation_check,
            automation::commands::release_mode_hold,
        automation::commands::refresh_forecast,
        automation::commands::get_automation_insights,
        automation::commands::get_automation_decisions,
        automation::commands::open_records_folder,
        automation::commands::mark_water_done,
        automation::commands::mark_geyser_done,
        automation::commands::read_scooter_now,
        automation::commands::answer_geyser_cloudy,
        automation::commands::skip_scooter_today,
        automation::commands::answer_loads_question,
        automation::commands::edit_load,
        automation::commands::name_load,
        automation::commands::forget_appliance,
        household::commands::get_household,
        household::commands::add_device,
        household::commands::update_device,
        household::commands::remove_device,
        household::commands::copy_production_devices,
        automation::commands::hotplate_done,
        automation::commands::skip_hotplate_today,
        automation::commands::get_geyser_remote,
        automation::commands::get_geyser_jobs,
        automation::commands::press_geyser_button,
        automation::commands::switch_geyser,
        automation::commands::start_timed,
        automation::commands::stop_timed,
        automation::commands::toggle_geyser_element,
        automation::commands::send_test_notification,
        quit::get_quit_prompt,
        quit::quit_dialog_shown,
        quit::stay_open,
        quit::quit_anyway,
        quit::make_safe_and_quit,
        device_services::set_phone_mode,
        energy::commands::get_energy_summary,
        energy::commands::set_bill_reading,
        energy::commands::set_active_meter,
        energy::commands::set_standby_watts,
        energy::commands::set_meter_alert,
        energy::commands::assign_meter_range,
        energy::commands::remove_meter_assignment,
        energy::commands::save_meter_readings,
        energy::commands::remove_meter_reading,
        energy::commands::save_last_bill_units,
        energy::commands::set_bill_rates,
        energy::commands::set_meters,
        remote::commands::get_remote_status,
        remote::commands::set_remote_enabled,
        remote::commands::regenerate_remote_pin,
        remote::commands::remove_remote_phone,
        tuya::commands::get_tuya,
        tuya::commands::save_tuya_account,
        tuya::commands::remove_tuya_account,
        tuya::commands::find_tuya_devices,
        tuya::commands::add_tuya_device,
        tuya::commands::update_tuya_device,
        tuya::commands::remove_tuya_device,
        tuya::commands::get_tuya_states,
        tuya::commands::set_tuya_switch,
        tuya::commands::cancel_tuya_countdown,
        tuya::commands::save_tuya_schedule,
        tuya::commands::remove_tuya_schedule,
        tuya::commands::get_tuya_log,
        tuya::commands::get_tuya_notes,
        tuya::commands::set_tuya_price,
        tuya::commands::get_tuya_energy,
        tuya::commands::find_tuya_scenes,
        tuya::commands::import_tuya_energy,
        tuya::commands::run_tuya_scene,
    ]
}

#[cfg(target_os = "android")]
fn commands() -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool {
    tauri::generate_handler![
        battery::commands::scan_bms_devices,
        battery::commands::get_battery_state,
        battery::commands::get_battery_connection,
        battery::commands::connect_bms_device,
        battery::commands::disconnect_bms_device,
        battery::commands::reconnect_saved_bms,
        battery::commands::get_saved_bms_device,
        battery::commands::set_saved_bms_device,
        battery::commands::forget_saved_bms,
        battery::commands::get_battery_reading,
        battery::commands::get_battery_setup,
        battery::commands::set_battery_setup,
        battery::commands::test_battery_source,
        inverter::commands::get_inverter_snapshot,
        inverter::commands::get_inverter_settings,
        inverter::commands::set_output_priority,
        inverter::commands::set_charger_priority,
        inverter::commands::set_ac_input_range,
        inverter::commands::set_grid_feed_in,
        inverter::commands::set_smart_load,
        inverter::commands::set_low_battery_cutoff_voltage,
        inverter::commands::set_high_cutoff_voltage,
        inverter::commands::set_low_dc_cutoff_soc,
        inverter::commands::set_max_total_charge_current,
        inverter::commands::set_max_utility_charge_current,
        inverter::commands::get_device_details,
        inverter::commands::get_solar_settings,
        inverter::commands::update_solar_settings,
        inverter::commands::find_solar_devices,
        inverter::commands::fill_site_from_station,
        inverter::sources::get_sources,
        inverter::sources::get_watchpower_reading,
        inverter::local::get_local_status,
        inverter::local::get_local_history,
        inverter::local::save_local_settings,
        inverter::sources::get_watchpower_account,
        inverter::sources::save_watchpower_account,
        inverter::sources::set_watchpower_panel_watts,
        inverter::sources::get_watchpower_outlook,
        inverter::sources::get_watchpower_sun_loads,
        inverter::sources::get_watchpower_loads,
        inverter::sources::save_watchpower_load,
        inverter::sources::remove_watchpower_load,
        inverter::sources::mark_watchpower_load,
        inverter::sources::get_watchpower_appliances,
        inverter::sources::add_watchpower_appliance,
        inverter::sources::update_watchpower_appliance,
        inverter::sources::remove_watchpower_appliance,
        inverter::sources::find_watchpower_devices,
        inverter::sources::hide_watchpower_device,
        inverter::sources::show_watchpower_device,
        inverter::sources::remove_watchpower_account,
        inverter::sources::remove_solar_account,
        ai::commands::ai_providers_get,
        ai::commands::ai_providers_save,
        ai::commands::ai_providers_reorder,
        ai::commands::ai_provider_test,
        ai::commands::ai_provider_models,
        ai::commands::ai_automation_status,
        automation::commands::get_automation_status,
        automation::commands::get_automation_config,
        automation::commands::update_automation_config,
        automation::commands::get_geyser_topups,
        automation::commands::set_geyser_topups,
        automation::commands::get_geyser_boost,
        automation::commands::save_geyser_boost,
        automation::commands::resume_geyser,
        automation::commands::force_automation_check,
            automation::commands::release_mode_hold,
        automation::commands::refresh_forecast,
        automation::commands::get_automation_insights,
        automation::commands::get_automation_decisions,
        automation::commands::open_records_folder,
        automation::commands::mark_water_done,
        automation::commands::mark_geyser_done,
        automation::commands::read_scooter_now,
        automation::commands::answer_geyser_cloudy,
        automation::commands::skip_scooter_today,
        automation::commands::answer_loads_question,
        automation::commands::edit_load,
        automation::commands::name_load,
        automation::commands::forget_appliance,
        household::commands::get_household,
        household::commands::add_device,
        household::commands::update_device,
        household::commands::remove_device,
        household::commands::copy_production_devices,
        automation::commands::hotplate_done,
        automation::commands::skip_hotplate_today,
        automation::commands::get_geyser_remote,
        automation::commands::get_geyser_jobs,
        automation::commands::press_geyser_button,
        automation::commands::switch_geyser,
        automation::commands::start_timed,
        automation::commands::stop_timed,
        automation::commands::toggle_geyser_element,
        automation::commands::send_test_notification,
        quit::get_quit_prompt,
        quit::quit_dialog_shown,
        quit::stay_open,
        quit::quit_anyway,
        quit::make_safe_and_quit,
        device_services::set_phone_mode,
        energy::commands::get_energy_summary,
        energy::commands::set_bill_reading,
        energy::commands::set_active_meter,
        energy::commands::set_standby_watts,
        energy::commands::set_meter_alert,
        energy::commands::assign_meter_range,
        energy::commands::remove_meter_assignment,
        energy::commands::save_meter_readings,
        energy::commands::remove_meter_reading,
        energy::commands::save_last_bill_units,
        energy::commands::set_bill_rates,
        energy::commands::set_meters,
        remote::commands::get_remote_status,
        remote::commands::set_remote_enabled,
        remote::commands::regenerate_remote_pin,
        remote::commands::remove_remote_phone,
        tuya::commands::get_tuya,
        tuya::commands::save_tuya_account,
        tuya::commands::remove_tuya_account,
        tuya::commands::find_tuya_devices,
        tuya::commands::add_tuya_device,
        tuya::commands::update_tuya_device,
        tuya::commands::remove_tuya_device,
        tuya::commands::get_tuya_states,
        tuya::commands::set_tuya_switch,
        tuya::commands::cancel_tuya_countdown,
        tuya::commands::save_tuya_schedule,
        tuya::commands::remove_tuya_schedule,
        tuya::commands::get_tuya_log,
        tuya::commands::get_tuya_notes,
        tuya::commands::set_tuya_price,
        tuya::commands::get_tuya_energy,
        tuya::commands::find_tuya_scenes,
        tuya::commands::import_tuya_energy,
        tuya::commands::run_tuya_scene,
        mobile::find_mac,
        mobile::import_mac_setup,
    ]
}

#[cfg(target_os = "android")]
fn bring_back_main_window(app: &tauri::AppHandle) -> tauri::Result<()> {
    let Some(config) = app.config().app.windows.iter().find(|window| window.label == "main") else {
        return Ok(());
    };
    tauri::WebviewWindowBuilder::from_config(app, config)?.build()?;
    Ok(())
}

#[cfg(target_os = "android")]
#[tauri::mobile_entry_point]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let handle = start_logging(app);
            if let Ok(dir) = handle.path().app_data_dir() {
                crate::ai::llm::set_key_state_dir(dir.clone());
                storage::init_secrets_file(dir.join("secrets.json"));
            }
            let records_root = handle
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir())
                .join("records");
            let mode = device_services::PhoneMode::load(&handle);
            start_core(app, &handle, records_root, mode);
            let remote = remote::RemoteState::new(load_remote_config(&handle).unwrap_or_default());
            app.manage(remote);
            mobile::remember_app(&handle);
            Ok(())
        })
        .invoke_handler(commands())
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run({
            let mut main_gone = false;
            let mut skip_this_loop = false;
            move |app, event| match &event {
                tauri::RunEvent::ExitRequested { api, code, .. } => {
                    if code.is_none() {
                        api.prevent_exit();
                    }
                }
                tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::Destroyed, .. } if label == "main" => {
                    main_gone = true;
                    skip_this_loop = true;
                }
                tauri::RunEvent::MainEventsCleared if main_gone => {
                    if std::mem::take(&mut skip_this_loop) {
                        return;
                    }
                    if app.get_webview_window("main").is_some() {
                        main_gone = false;
                    } else {
                        match bring_back_main_window(app) {
                            Ok(()) => main_gone = false,
                            Err(error) => tracing::warn!("could not bring the app window back yet: {error}"),
                        }
                    }
                }
                _ => {}
            }
        });
}

#[cfg(not(target_os = "android"))]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .setup(|app| {
            storage::init_keychain_service(&app.config().identifier);
            let handle = start_logging(app);
            if let Ok(dir) = handle.path().app_data_dir() {
                crate::ai::llm::set_key_state_dir(dir);
            }
            automation::agent::locate_agent(handle.path().resource_dir().ok());

            let records_root = handle
                .path()
                .document_dir()
                .unwrap_or_else(|_| std::env::temp_dir())
                .join(&handle.package_info().name);
            start_core(app, &handle, records_root, device_services::PhoneMode::Standalone);

            let remote = remote::RemoteState::new(load_remote_config(&handle).unwrap_or_default());
            app.manage(remote.clone());
            #[cfg(target_os = "macos")]
            quit::macos::install(&handle);
            let remote_app = handle.clone();
            tauri::async_runtime::spawn(async move {
                if remote.enabled().await {
                    remote.start(&remote_app).await;
                }
            });
            Ok(())
        })
        .invoke_handler(commands())
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| match event {
            tauri::RunEvent::WindowEvent { label, event: tauri::WindowEvent::CloseRequested { api, .. }, .. } if label == "main" => {
                if quit::hold(app) {
                    api.prevent_close();
                }
            }
            tauri::RunEvent::Exit => keep_awake::release(),
            _ => {}
        });
}
