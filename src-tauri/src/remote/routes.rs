use std::convert::Infallible;

use axum::body::Bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;

use super::{PairError, RemoteState};
use crate::{automation, battery, energy, inverter};

const DESKTOP_ONLY: &[&str] = &[
    "scan_bms_devices",
    "connect_bms_device",
    "disconnect_bms_device",
    "reconnect_saved_bms",
    "set_saved_bms_device",
    "update_solar_settings",
    "find_solar_devices",
    "fill_site_from_station",
    "open_records_folder",
    "send_test_notification",
    "get_remote_status",
    "set_remote_enabled",
    "regenerate_remote_pin",
    "remove_remote_phone",
    "forget_saved_bms",
    "set_battery_setup",
    "test_battery_source",
    "hide_watchpower_device",
    "show_watchpower_device",
    "remove_watchpower_account",
    "remove_solar_account",
    "copy_production_devices",
    "set_watchpower_panel_watts",
    "add_watchpower_appliance",
    "update_watchpower_appliance",
    "remove_watchpower_appliance",
    "save_watchpower_load",
    "remove_watchpower_load",
    "set_meters",
    "ai_providers_get",
    "ai_providers_save",
    "ai_providers_reorder",
    "ai_provider_test",
    "ai_provider_models",
    "save_local_settings",
    "get_quit_prompt",
    "quit_dialog_shown",
    "stay_open",
    "quit_anyway",
    "make_safe_and_quit",
];

#[derive(Clone)]
pub(super) struct Ctx {
    pub app: AppHandle,
    pub remote: RemoteState,
    pub shutdown: watch::Receiver<bool>,
}

pub(super) fn router(ctx: Ctx) -> Router {
    Router::new()
        .route("/api/pair", post(pair))
        .route("/api/session", get(session))
        .route("/api/invoke/{command}", post(invoke))
        .route("/api/events", get(events))
        .fallback(asset)
        .layer(middleware::from_fn(allow_android_app))
        .with_state(ctx)
}

const ANDROID_APP_ORIGINS: &[&str] = &["http://tauri.localhost", "https://tauri.localhost"];

async fn allow_android_app(request: Request, next: Next) -> Response {
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .filter(|origin| ANDROID_APP_ORIGINS.iter().any(|allowed| origin.as_bytes() == allowed.as_bytes()))
        .cloned();
    let mut response = if origin.is_some() && request.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(request).await
    };
    if let Some(origin) = origin {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("authorization, content-type"));
        headers.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, OPTIONS"));
        headers.insert(header::VARY, HeaderValue::from_static("origin"));
    }
    response
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
}

fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, "This phone is not paired. Enter the PIN from the desktop app.").into_response()
}

#[derive(Deserialize)]
struct PairBody {
    pin: String,
    #[serde(default)]
    name: Option<String>,
}

async fn pair(State(ctx): State<Ctx>, Json(body): Json<PairBody>) -> Response {
    match ctx.remote.pair(&ctx.app, body.pin.trim(), body.name.as_deref()).await {
        Ok(token) => Json(json!({ "token": token, "computer": crate::computer::kind() })).into_response(),
        Err(PairError::WrongPin) => (StatusCode::UNAUTHORIZED, "That PIN is not right.").into_response(),
        Err(PairError::Locked(seconds)) => (
            StatusCode::TOO_MANY_REQUESTS,
            format!("Too many wrong tries. Wait {seconds}s and try again."),
        )
            .into_response(),
        Err(PairError::Save(error)) => (StatusCode::INTERNAL_SERVER_ERROR, error).into_response(),
    }
}

async fn session(State(ctx): State<Ctx>, headers: HeaderMap) -> Response {
    let acting = if crate::one_controller::wants(ctx.app.state::<automation::AutomationState>().inner()).await { "on" } else { "off" };
    let mut response = if ctx.remote.is_authorized(bearer(&headers)).await {
        Json(json!({ "ok": true, "computer": crate::computer::kind() })).into_response()
    } else {
        unauthorized()
    };
    response.headers_mut().insert(super::discover::AUTOMATION_HEADER, HeaderValue::from_static(acting));
    response
}

async fn invoke(State(ctx): State<Ctx>, Path(command): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    if !ctx.remote.is_authorized(bearer(&headers)).await {
        return unauthorized();
    }
    if DESKTOP_ONLY.contains(&command.as_str()) {
        return (StatusCode::FORBIDDEN, "This can only be done on the desktop app.").into_response();
    }
    let args: Value = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(value) => value,
            Err(error) => return (StatusCode::BAD_REQUEST, error.to_string()).into_response(),
        }
    };
    match dispatch(&ctx.app, &command, &args).await {
        Ok(Some(value)) => Json(value).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, format!("Unknown command {command}.")).into_response(),
        Err(error) => (StatusCode::UNPROCESSABLE_ENTITY, error).into_response(),
    }
}

fn arg<T: DeserializeOwned>(args: &Value, key: &str) -> Result<T, String> {
    serde_json::from_value(args.get(key).cloned().unwrap_or(Value::Null)).map_err(|error| format!("Bad `{key}`: {error}"))
}

fn to_json<T: Serialize>(result: Result<T, String>) -> Result<Option<Value>, String> {
    let value = result?;
    serde_json::to_value(value).map(Some).map_err(|error| error.to_string())
}

async fn dispatch(app: &AppHandle, command: &str, args: &Value) -> Result<Option<Value>, String> {
    use automation::commands as auto;
    use battery::commands as bat;
    use energy::commands as en;
    use inverter::commands as inv;
    use crate::tuya::commands as tuya;

    match command {
        "get_battery_state" => to_json(bat::get_battery_state(app.state()).await),
        "get_battery_connection" => to_json(bat::get_battery_connection(app.state()).await),
        "get_saved_bms_device" => to_json(bat::get_saved_bms_device(app.clone()).await),
        "get_battery_reading" => to_json(bat::get_battery_reading(app.clone(), app.state()).await),
        "get_battery_setup" => to_json(bat::get_battery_setup(app.clone()).await),

        "forget_saved_bms" => to_json(bat::forget_saved_bms(app.clone(), app.state()).await),

        "get_inverter_snapshot" => to_json(inv::get_inverter_snapshot(app.state(), app.state(), app.clone()).await),
        "get_inverter_settings" => to_json(inv::get_inverter_settings(app.state(), arg(args, "deviceId")?).await),
        "set_output_priority" => {
            to_json(inv::set_output_priority(app.state(), app.state(), arg(args, "mode")?, arg(args, "deviceId")?).await)
        }
        "set_charger_priority" => {
            to_json(inv::set_charger_priority(app.state(), app.state(), arg(args, "mode")?, arg(args, "deviceId")?).await)
        }
        "set_ac_input_range" => {
            to_json(inv::set_ac_input_range(app.state(), arg(args, "enabled")?, arg(args, "deviceId")?).await)
        }
        "set_grid_feed_in" => to_json(inv::set_grid_feed_in(app.state(), arg(args, "enabled")?, arg(args, "deviceId")?).await),
        "set_smart_load" => to_json(inv::set_smart_load(app.state(), app.state(), arg(args, "enabled")?, arg(args, "deviceId")?).await),
        "set_low_battery_cutoff_voltage" => to_json(
            inv::set_low_battery_cutoff_voltage(app.state(), arg(args, "value")?, arg(args, "deviceId")?).await,
        ),
        "set_high_cutoff_voltage" => {
            to_json(inv::set_high_cutoff_voltage(app.state(), arg(args, "value")?, arg(args, "deviceId")?).await)
        }
        "set_low_dc_cutoff_soc" => {
            to_json(inv::set_low_dc_cutoff_soc(app.state(), arg(args, "value")?, arg(args, "deviceId")?).await)
        }
        "set_max_total_charge_current" => to_json(
            inv::set_max_total_charge_current(app.state(), arg(args, "value")?, arg(args, "deviceId")?).await,
        ),
        "set_max_utility_charge_current" => to_json(
            inv::set_max_utility_charge_current(app.state(), arg(args, "value")?, arg(args, "deviceId")?).await,
        ),
        "get_device_details" => to_json(inv::get_device_details(app.state(), arg(args, "deviceId")?).await),
        "get_solar_settings" => to_json(inv::get_solar_settings(app.clone()).await),
        "get_local_status" => to_json(Ok(inverter::local::get_local_status(app.state()))),
        "get_local_history" => to_json(Ok(inverter::local::get_local_history(app.state()))),
        "get_sources" => to_json(inverter::sources::get_sources(app.clone(), app.state()).await),
        "get_watchpower_reading" => to_json(
            inverter::sources::get_watchpower_reading(app.clone(), app.state(), arg(args, "sn")?, arg(args, "fresh")?).await,
        ),
        "get_watchpower_outlook" => to_json(
            inverter::sources::get_watchpower_outlook(
                app.clone(),
                app.state(),
                app.state(),
                arg(args, "sn")?,
                arg(args, "refresh")?,
            )
            .await,
        ),
        "get_watchpower_sun_loads" => to_json(
            inverter::sources::get_watchpower_sun_loads(app.clone(), app.state(), app.state(), arg(args, "sn")?).await,
        ),
        "get_watchpower_loads" => to_json(inverter::sources::get_watchpower_loads(app.clone(), arg(args, "sn")?).await),
        "save_watchpower_load" => {
            to_json(inverter::sources::save_watchpower_load(app.clone(), arg(args, "sn")?, arg(args, "load")?).await)
        }
        "remove_watchpower_load" => {
            to_json(inverter::sources::remove_watchpower_load(app.clone(), arg(args, "sn")?, arg(args, "kind")?).await)
        }
        "mark_watchpower_load" => to_json(
            inverter::sources::mark_watchpower_load(app.clone(), arg(args, "sn")?, arg(args, "kind")?, arg(args, "mark")?)
                .await,
        ),
        "get_watchpower_appliances" => to_json(inverter::sources::get_watchpower_appliances(app.clone()).await),
        "add_watchpower_appliance" => to_json(
            inverter::sources::add_watchpower_appliance(app.clone(), arg(args, "name")?, arg(args, "appliance")?).await,
        ),
        "update_watchpower_appliance" => {
            to_json(inverter::sources::update_watchpower_appliance(app.clone(), arg(args, "device")?).await)
        }
        "remove_watchpower_appliance" => {
            to_json(inverter::sources::remove_watchpower_appliance(app.clone(), arg(args, "id")?).await)
        }
        "get_watchpower_account" => to_json(inverter::sources::get_watchpower_account(app.clone()).await),
        "set_watchpower_panel_watts" => to_json(
            inverter::sources::set_watchpower_panel_watts(app.clone(), arg(args, "sn")?, arg(args, "watts")?).await,
        ),
        "hide_watchpower_device" => {
            to_json(inverter::sources::hide_watchpower_device(app.clone(), arg(args, "sn")?).await)
        }
        "show_watchpower_device" => {
            to_json(inverter::sources::show_watchpower_device(app.clone(), arg(args, "sn")?).await)
        }
        "remove_watchpower_account" => {
            to_json(inverter::sources::remove_watchpower_account(app.clone(), app.state(), app.state()).await)
        }
        "remove_solar_account" => to_json(inverter::sources::remove_solar_account(app.clone(), app.state()).await),
        "get_phone_setup" => to_json(phone_setup(app)),
        "ai_automation_status" => to_json(crate::ai::commands::ai_automation_status(app.state()).await),

        "get_automation_status" => to_json(auto::get_automation_status(app.state()).await),
        "get_automation_config" => to_json(auto::get_automation_config(app.state()).await),
        "update_automation_config" => {
            to_json(auto::update_automation_config(app.clone(), app.state(), arg(args, "config")?).await)
        }
        "get_geyser_topups" => to_json(auto::get_geyser_topups(app.state()).await),
        "set_geyser_topups" => to_json(auto::set_geyser_topups(app.clone(), app.state(), arg(args, "topups")?).await),
        "get_geyser_boost" => to_json(auto::get_geyser_boost(app.state()).await),
        "save_geyser_boost" => to_json(auto::save_geyser_boost(app.clone(), app.state(), arg(args, "settings")?).await),
        "resume_geyser" => to_json(auto::resume_geyser(app.state()).await),
        "start_timed" => to_json(auto::start_timed(app.state(), app.state(), arg(args, "request")?).await),
        "stop_timed" => to_json(auto::stop_timed(app.state(), arg(args, "control")?).await),
        "release_mode_hold" => to_json(auto::release_mode_hold(app.state()).await),
        "force_automation_check" => to_json(auto::force_automation_check(app.state()).await),
        "refresh_forecast" => to_json(auto::refresh_forecast(app.state()).await),
        "get_automation_insights" => to_json(auto::get_automation_insights(app.state()).await),
        "get_automation_decisions" => to_json(auto::get_automation_decisions(app.state(), arg(args, "limit")?).await),
        "mark_water_done" => to_json(auto::mark_water_done(app.clone(), app.state()).await),
        "mark_geyser_done" => to_json(auto::mark_geyser_done(app.clone(), app.state()).await),
        "answer_geyser_cloudy" => to_json(auto::answer_geyser_cloudy(app.clone(), app.state(), arg(args, "onNow")?).await),
        "skip_scooter_today" => to_json(auto::skip_scooter_today(app.clone(), app.state()).await),
        "edit_load" => to_json(auto::edit_load(app.clone(), app.state(), arg(args, "edit")?).await),
        "name_load" => to_json(auto::name_load(app.state(), arg(args, "name")?).await),
        "forget_appliance" => to_json(auto::forget_appliance(app.clone(), app.state(), arg(args, "name")?).await),
        "get_household" => to_json(crate::household::commands::get_household(app.clone()).await),
        "add_device" => to_json(
            crate::household::commands::add_device(
                app.clone(),
                app.state(),
                arg(args, "kind")?,
                arg(args, "name")?,
                arg(args, "appliance")?,
            )
            .await,
        ),
        "update_device" => {
            to_json(crate::household::commands::update_device(app.clone(), app.state(), arg(args, "device")?).await)
        }
        "remove_device" => {
            to_json(crate::household::commands::remove_device(app.clone(), app.state(), arg(args, "id")?).await)
        }
        "answer_loads_question" => to_json(auto::answer_loads_question(app.state(), arg(args, "yes")?).await),
        "hotplate_done" => to_json(auto::hotplate_done(app.state()).await),
        "skip_hotplate_today" => to_json(auto::skip_hotplate_today(app.clone(), app.state()).await),
        "read_scooter_now" => to_json(auto::read_scooter_now(app.state(), app.state(), arg(args, "powerCycle")?).await),
        "get_geyser_remote" => to_json(auto::get_geyser_remote(app.state()).await),
        "get_geyser_jobs" => to_json(auto::get_geyser_jobs(app.state()).await),
        "press_geyser_button" => to_json(auto::press_geyser_button(app.state(), arg(args, "name")?).await),
        "switch_geyser" => to_json(auto::switch_geyser(app.state(), arg(args, "watts")?, arg(args, "minutes")?).await),
        "toggle_geyser_element" => to_json(auto::toggle_geyser_element(app.state(), arg(args, "name")?).await),

        "get_energy_summary" => to_json(en::get_energy_summary(app.clone(), app.state(), app.state(), arg(args, "sn")?).await),
        "set_bill_reading" => to_json(en::set_bill_reading(app.clone(), app.state(), app.state(), arg(args, "day")?, arg(args, "time")?, arg(args, "sn")?).await),
        "set_standby_watts" => to_json(en::set_standby_watts(app.clone(), app.state(), app.state(), arg(args, "watts")?, arg(args, "sn")?).await),
        "set_meter_alert" => to_json(en::set_meter_alert(app.clone(), app.state(), app.state(), arg(args, "units")?, arg(args, "sn")?).await),
        "assign_meter_range" => to_json(
            en::assign_meter_range(app.clone(), app.state(), app.state(), arg(args, "from")?, arg(args, "to")?, arg(args, "meter")?, arg(args, "sn")?).await,
        ),
        "remove_meter_assignment" => to_json(en::remove_meter_assignment(app.clone(), app.state(), app.state(), arg(args, "from")?, arg(args, "sn")?).await),
        "save_meter_readings" => to_json(
            en::save_meter_readings(
                app.clone(),
                app.state(),
                app.state(),
                arg(args, "baseAt")?,
                arg(args, "base")?,
                arg(args, "at")?,
                arg(args, "values")?,
                arg(args, "sn")?,
            )
            .await,
        ),
        "save_last_bill_units" => {
            to_json(en::save_last_bill_units(app.clone(), app.state(), app.state(), arg(args, "start")?, arg(args, "values")?, arg(args, "sn")?).await)
        }
        "set_meters" => to_json(en::set_meters(app.clone(), app.state(), app.state(), arg(args, "meters")?, arg(args, "sn")?).await),
        "set_bill_rates" => to_json(
            en::set_bill_rates(app.clone(), app.state(), app.state(), arg(args, "fpa")?, arg(args, "qtr")?, arg(args, "adjustment")?, arg(args, "sn")?).await,
        ),
        "remove_meter_reading" => to_json(en::remove_meter_reading(app.clone(), app.state(), app.state(), arg(args, "at")?, arg(args, "sn")?).await),
        "set_active_meter" => {
            to_json(en::set_active_meter(app.clone(), app.state(), app.state(), arg(args, "meter")?, arg(args, "at")?, arg(args, "sn")?).await)
        }

        "get_tuya" => to_json(tuya::get_tuya(app.state()).await),
        "save_tuya_account" => to_json(
            tuya::save_tuya_account(app.clone(), app.state(), arg(args, "region")?, arg(args, "accessId")?, arg(args, "accessSecret")?, arg(args, "uid")?).await,
        ),
        "remove_tuya_account" => to_json(tuya::remove_tuya_account(app.clone(), app.state()).await),
        "find_tuya_devices" => to_json(tuya::find_tuya_devices(app.state()).await),
        "add_tuya_device" => to_json(tuya::add_tuya_device(app.clone(), app.state(), arg(args, "id")?, arg(args, "name")?, arg(args, "watts")?).await),
        "update_tuya_device" => to_json(
            tuya::update_tuya_device(app.clone(), app.state(), arg(args, "id")?, arg(args, "name")?, arg(args, "watts")?, arg(args, "cutBelowSoc")?, arg(args, "cutOnOutage")?)
                .await,
        ),
        "remove_tuya_device" => to_json(tuya::remove_tuya_device(app.clone(), app.state(), arg(args, "id")?).await),
        "get_tuya_states" => to_json(tuya::get_tuya_states(app.state()).await),
        "set_tuya_switch" => to_json(tuya::set_tuya_switch(app.clone(), app.state(), arg(args, "id")?, arg(args, "on")?, arg(args, "minutes")?).await),
        "cancel_tuya_countdown" => to_json(tuya::cancel_tuya_countdown(app.clone(), app.state(), arg(args, "id")?).await),
        "save_tuya_schedule" => to_json(tuya::save_tuya_schedule(app.clone(), app.state(), arg(args, "schedule")?).await),
        "remove_tuya_schedule" => to_json(tuya::remove_tuya_schedule(app.clone(), app.state(), arg(args, "id")?).await),
        "get_tuya_log" => to_json(tuya::get_tuya_log(app.state()).await),
        "get_tuya_notes" => to_json(tuya::get_tuya_notes(app.state()).await),
        "set_tuya_price" => to_json(tuya::set_tuya_price(app.clone(), app.state(), arg(args, "price")?).await),
        "get_tuya_energy" => to_json(tuya::get_tuya_energy(app.clone(), app.state()).await),
        "import_tuya_energy" => to_json(tuya::import_tuya_energy(app.clone(), app.state()).await),
        "find_tuya_scenes" => to_json(tuya::find_tuya_scenes(app.state()).await),
        "run_tuya_scene" => to_json(tuya::run_tuya_scene(app.state(), arg(args, "homeId")?, arg(args, "sceneId")?, arg(args, "name")?).await),

        _ => Ok(None),
    }
}

#[derive(Serialize)]
struct PhoneSetup {
    settings: crate::storage::AppSettings,
    password: String,
    watchpower_user: String,
    watchpower_password: String,
    bms_name: Option<String>,
    battery: crate::household::BatterySpec,
}

fn phone_setup(app: &AppHandle) -> Result<PhoneSetup, String> {
    Ok(PhoneSetup {
        settings: crate::storage::load_app_settings(app),
        password: crate::storage::get_solar_password()?.unwrap_or_default(),
        watchpower_user: crate::storage::load_watchpower_user(app),
        watchpower_password: crate::storage::get_watchpower_password()?.unwrap_or_default(),
        bms_name: crate::storage::load_saved_ble_device(app)
            .map(|device| device.name)
            .filter(|name| !name.is_empty()),
        battery: crate::storage::load_household(app).battery(),
    })
}

#[derive(Deserialize)]
struct EventsQuery {
    token: Option<String>,
}

async fn events(State(ctx): State<Ctx>, Query(query): Query<EventsQuery>) -> Response {
    if !ctx.remote.is_authorized(query.token.as_deref()).await {
        return unauthorized();
    }
    let receiver = crate::events::subscribe_remote();
    let state = (receiver, ctx.shutdown.clone(), ctx.remote.clone(), query.token);
    let stream = futures_util::stream::unfold(state, |(mut receiver, mut shutdown, remote, token)| async move {
        loop {
            let message = tokio::select! {
                _ = shutdown.wait_for(|stop| *stop) => return None,
                message = receiver.recv() => message,
            };
            match message {
                Ok((name, data)) => {
                    if !remote.is_authorized(token.as_deref()).await {
                        return None;
                    }
                    let event = Event::default().event(name).data(data);
                    return Some((Ok::<_, Infallible>(event), (receiver, shutdown, remote, token)));
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default()).into_response()
}

async fn asset(State(ctx): State<Ctx>, uri: Uri) -> Response {
    let path = uri.path();
    if path.starts_with("/api/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    match ctx.app.asset_resolver().get(path.to_string()) {
        Some(asset) => {
            let cache = if path.starts_with("/assets/") {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            (
                [(header::CONTENT_TYPE, asset.mime_type().to_string()), (header::CACHE_CONTROL, cache.to_string())],
                asset.bytes().to_vec(),
            )
                .into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            "The phone view is served from the built app. During development open the Vite dev server with --host instead.",
        )
            .into_response(),
    }
}
