package dev.dioxus.main

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ApplicationInfo
import android.hardware.input.InputManager
import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbEndpoint
import android.hardware.usb.UsbInterface
import android.hardware.usb.UsbManager
import android.os.BatteryManager
import android.os.Build
import android.os.Bundle
import android.os.CombinedVibration
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.os.VibrationEffect
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowManager
import android.webkit.JavascriptInterface
import android.webkit.WebSettings
import android.webkit.WebView
import androidx.core.content.ContextCompat
import org.json.JSONArray
import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * KAVACH C2 console activity.
 *
 *  * The UI is served from https://dioxus.index.html (a secure context, required for WebRTC),
 *    while the backend on the radio LAN speaks plain http:// + ws://: allow that mixed content.
 *  * Operator HUD (integrated from EOD_v1 "KAVACH Control v4"): this activity runs the control
 *    engine natively - USB serial to the transmitter / receiver board, the Bluetooth controller
 *    (DualSense), the `$CTL` / `$TLM` protocol - and exposes it to the UI as `window.KavachHud`;
 *    the engine pushes its state to the UI ~10x a second through `window.__kvPush`.
 */
class MainActivity : WryActivity() {
    private var web: WebView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Operator console: never let the screen sleep during a mission.
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        // Test builds: allow chrome://inspect from the laptop (USB) to debug the console in the field.
        if ((applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0) {
            WebView.setWebContentsDebuggingEnabled(true)
        }
        Kavach.init(applicationContext)
        Kavach.engine.pusher = { json ->
            val w = web
            w?.post { w.evaluateJavascript("window.__kvPush&&window.__kvPush($json)", null) }
        }
        if (Build.VERSION.SDK_INT >= 30) {
            // controller events as they arrive instead of once per frame
            window.decorView.requestUnbufferedDispatch(InputDevice.SOURCE_JOYSTICK)
        }
    }

    override fun onWebViewCreate(webView: WebView) {
        webView.settings.mixedContentMode = WebSettings.MIXED_CONTENT_ALWAYS_ALLOW
        webView.settings.mediaPlaybackRequiresUserGesture = false
        webView.addJavascriptInterface(KavachBridge(), "KavachHud")
        web = webView
    }

    override fun onResume() {
        super.onResume()
        Kavach.link.scan()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        Kavach.link.scan() // USB_DEVICE_ATTACHED
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        Kavach.windowFocus(hasFocus)
    }

    // Controller input goes to the engine; everything else to the WebView.
    override fun dispatchKeyEvent(event: KeyEvent): Boolean =
        Kavach.gamepad.onKeyEvent(event) || super.dispatchKeyEvent(event)

    override fun dispatchGenericMotionEvent(ev: MotionEvent): Boolean =
        Kavach.gamepad.onMotionEvent(ev) || super.dispatchGenericMotionEvent(ev)
}

/**
 * Build fix: dx 0.7 always generates wry's Kotlin glue in package `dev.dioxus.main`, and wry's
 * Logger.kt reads `BuildConfig.DEBUG` from that package - but Gradle generates BuildConfig in the
 * app namespace (= bundle identifier in Dioxus.toml). Forward to the real one.
 * If you change `identifier` in Dioxus.toml, change the package name below to match.
 */
object BuildConfig {
    @JvmField
    val DEBUG: Boolean = com.kavach.c2console.BuildConfig.DEBUG
}

// ================================================================================================
// JavaScript bridge: window.KavachHud.<method>(...)   (called on the WebView's JavaBridge thread)

class KavachBridge {
    private val e get() = Kavach.engine

    @JavascriptInterface fun available(): Boolean = true
    @JavascriptInterface fun engage() = e.ui { engage("CONSOLE") }
    @JavascriptInterface fun forceRelease() = e.ui { release(fromConsole = true) }
    @JavascriptInterface fun beginRelease() = e.ui { if (state.operatorEstop) beginHold(2) }
    @JavascriptInterface fun endRelease() = e.ui { if (holdSource == 2) cancelHold() }
    @JavascriptInterface fun perform(type: String, index: Int, down: Boolean) {
        val t = ActionType.of(type) ?: return
        e.ui { perform(ButtonAction(t, index), down, fromButton = false) }
    }
    @JavascriptInterface fun setLimit(n: Int) = e.ui { setLimit(n) }
    @JavascriptInterface fun changeLimit(delta: Int) = e.ui { changeLimit(delta) }
    @JavascriptInterface fun sendCommand(text: String, label: String) = e.ui { sendCommand(text, label) }
    @JavascriptInterface fun beginCapture(type: String, index: Int, label: String) {
        val t = ActionType.of(type) ?: return
        e.ui { state = state.copy(captureTarget = ButtonAction(t, index), captureLabel = label) }
    }
    @JavascriptInterface fun cancelCapture() = e.ui { state = state.copy(captureTarget = null, captureLabel = "") }
    @JavascriptInterface fun clearAssignment(type: String, index: Int) {
        val t = ActionType.of(type) ?: return
        val a = ButtonAction(t, index)
        Kavach.settings.update { s -> s.copy(mapping = s.mapping.filterValues { it != a }) }
    }
    @JavascriptInterface fun setMapping(button: String, type: String, index: Int) {
        val b = ControllerButton.entries.firstOrNull { it.name == button } ?: return
        if (!b.assignable) return
        val t = ActionType.of(type)
        Kavach.settings.update { s ->
            val m = s.mapping.toMutableMap()
            if (t == null || t == ActionType.NONE) m.remove(b) else m[b] = ButtonAction(t, index)
            s.copy(mapping = m)
        }
    }
    @JavascriptInterface fun resetMapping() = Kavach.settings.update { it.copy(mapping = AppSettings.DEFAULT_MAPPING) }
    @JavascriptInterface fun updateSettings(json: String) {
        try { Kavach.settings.patch(JSONObject(json)) } catch (_: Exception) { }
    }
    @JavascriptInterface fun requestAir(air: Int, pwr: Int) = e.ui { requestAir(air, pwr) }
    @JavascriptInterface fun identify() = e.ui { lastHelloMs = 0; Kavach.link.send(Proto.build("HELLO")) }
    @JavascriptInterface fun retryUsb() = Kavach.link.retry()
    @JavascriptInterface fun sendRaw(text: String) {
        Kavach.link.send(if (text.endsWith("\n")) text else text + "\n")
    }
    @JavascriptInterface fun console(includeHeartbeat: Boolean): String = Kavach.console.snapshotJson(includeHeartbeat)
    @JavascriptInterface fun clearConsole() = Kavach.console.clear()
}

// ================================================================================================
// process-wide singletons

object Kavach {
    lateinit var settings: SettingsStore
    lateinit var console: ConsoleLog
    lateinit var link: UsbSerialLink
    lateinit var gamepad: GamepadManager
    lateinit var engine: ControlEngine
    @Volatile var foreground = false

    fun init(app: Context) {
        if (::engine.isInitialized) return
        settings = SettingsStore(app)
        console = ConsoleLog()
        gamepad = GamepadManager(app)
        link = UsbSerialLink(app, console, { settings.value.baudRate }) { line -> engine.onLine(line) }
        val battery = app.getSystemService(Context.BATTERY_SERVICE) as BatteryManager
        engine = ControlEngine {
            battery.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY).takeIf { it in 0..100 }
        }
        gamepad.onButton = { ev -> engine.ui { onButton(ev) } }
        gamepad.onConnection = { c, name ->
            engine.ui {
                if (c) toast("Controller connected: $name", "OK")
                else toast("Controller disconnected: brakes applied, drive disabled", "ERROR")
            }
        }
        gamepad.start()
        link.start()
        engine.start()
        console.sys("KAVACH operator HUD started")
    }

    /** Drive is only enabled while the app window has input focus (EOD safety chain). */
    fun windowFocus(hasFocus: Boolean) {
        if (!hasFocus) gamepad.resetInputs()
        foreground = hasFocus
    }
}

// ================================================================================================
// protocol (docs/KAVACH_PROTOCOL.md)

enum class Role { UNKNOWN, TX, RX }

object Proto {
    fun checksum(body: String): Int {
        var c = 0
        for (ch in body) {
            if (ch == '*') break
            c = c xor (ch.code and 0xFF)
        }
        return c
    }

    /** "CTL,…" -> "$CTL,…*HH\n" */
    fun build(body: String): String = "$" + body + "*" + "%02X".format(checksum(body)) + "\n"

    class Line(val type: String, val fields: List<String>) {
        fun kv(): Map<String, String> = fields.mapNotNull {
            val i = it.indexOf('=')
            if (i > 0) it.substring(0, i) to it.substring(i + 1) else null
        }.toMap()
    }

    /** Null for non-protocol lines or a bad checksum. */
    fun parse(raw: String): Line? {
        val line = raw.trim()
        if (line.isEmpty() || line[0] != '$') return null
        val star = line.lastIndexOf('*')
        val body = if (star > 0) line.substring(1, star) else line.substring(1)
        if (star > 0) {
            val cs = line.substring(star + 1).take(2).toIntOrNull(16) ?: return null
            if (cs != checksum(body)) return null
        }
        val parts = body.split(',')
        return Line(parts.first(), parts.drop(1))
    }

    fun isHeartbeat(line: String): Boolean = line.startsWith("\$CTL") || line.startsWith("\$PING") || line.startsWith("\$TLM")
}

/** One `$TLM` line, normalised for both roles. */
data class Telemetry(
    val role: Role, val receivedAt: Long,
    val link: Boolean, val rssi: Int?, val remoteRssi: Int?, val abMs: Float?, val baMs: Float?,
    val airIdx: Int?, val pwrDbm: Int?, val sent: Long?, val acked: Long?, val lossPct: Int?, val crcErr: Long?,
    val hostOk: Boolean, val txEstop: Boolean, val txEmergencySent: Boolean, val cfgState: Int,
    val rxValid: Boolean, val rxAgeMs: Long?, val soc: Int?, val battMv: Int?, val tempC: Float?,
    val rxEstop: Boolean, val rxEmergency: Boolean, val rxOverride: Boolean, val rxComm: Boolean, val rxRecenter: Boolean,
    val relayBits: Int, val wheelL: Int, val wheelR: Int, val driveSpeed: Int, val usbSource: Boolean,
    val rxCount: Long?, val outputsSent: Int?, val standby: Boolean, val unlockPct: Int, val standbyInS: Int?,
) {
    fun toJson(now: Long): JSONObject {
        val fresh = now - receivedAt < 1500
        return JSONObject().apply {
            put("fresh", fresh); put("rxFresh", fresh && rxValid); put("ageMs", now - receivedAt)
            put("link", link); putN("rssi", rssi); putN("remoteRssi", remoteRssi); putN("abMs", abMs); putN("baMs", baMs)
            putN("airIdx", airIdx); putN("pwrDbm", pwrDbm); putN("lossPct", lossPct); putN("crcErr", crcErr)
            put("hostOk", hostOk); put("txEstop", txEstop); put("cfgState", cfgState); put("rxValid", rxValid)
            putN("soc", soc); putN("battMv", battMv); putN("tempC", tempC)
            put("rxEstop", rxEstop); put("rxEmergency", rxEmergency); put("rxOverride", rxOverride); put("rxComm", rxComm)
            put("rxRecenter", rxRecenter); put("relayBits", relayBits); put("wheelL", wheelL); put("wheelR", wheelR)
            put("driveSpeed", driveSpeed); put("usbSource", usbSource); put("standby", standby); put("unlockPct", unlockPct)
            putN("standbyInS", standbyInS)
        }
    }

    private fun JSONObject.putN(k: String, v: Any?) { put(k, v ?: JSONObject.NULL) }

    companion object {
        fun parse(kv: Map<String, String>, now: Long): Telemetry {
            fun int(k: String) = kv[k]?.toIntOrNull()
            fun long(k: String) = kv[k]?.toLongOrNull()
            fun flag(k: String) = kv[k] == "1"
            val role = when (kv["role"]) { "TX" -> Role.TX; "RX" -> Role.RX; else -> Role.UNKNOWN }
            return Telemetry(
                role = role, receivedAt = now,
                link = flag("link"), rssi = int("rssi"), remoteRssi = int("rrssi"),
                abMs = int("ab")?.let { it / 10f }, baMs = int("ba")?.let { it / 10f },
                airIdx = int("air"), pwrDbm = int("pwr"), sent = long("sent"), acked = long("acked"),
                lossPct = int("loss"), crcErr = long("crc"),
                hostOk = flag("host"), txEstop = flag("txest"), txEmergencySent = flag("temg"), cfgState = int("cfg") ?: 0,
                rxValid = if (role == Role.RX) true else flag("rxv"), rxAgeMs = long("rxage"),
                soc = int("soc"), battMv = int("vb"), tempC = int("tmp")?.let { it / 10f },
                rxEstop = flag("est"), rxEmergency = flag("remg"), rxOverride = flag("ovr"), rxComm = flag("comm"),
                rxRecenter = flag("rec"), relayBits = int("rly") ?: 0, wheelL = int("wl") ?: 0, wheelR = int("wr") ?: 0,
                driveSpeed = int("spd") ?: 0, usbSource = if (role == Role.RX) int("src") == 2 else flag("usb"),
                rxCount = long("rxcnt"), outputsSent = int("tout"), standby = flag("sby"), unlockPct = int("unl") ?: 0,
                standbyInS = int("sbin"),
            )
        }
    }
}

object AirRates {
    val LABELS = listOf("0.3", "1.2", "2.4", "4.8", "9.6", "19.2", "38.4", "62.5")
    fun label(idx: Int?) = idx?.let { LABELS.getOrNull(it) }?.let { "$it kbps" } ?: "--"
}

// ================================================================================================
// settings (same JSON as EOD_v1, SharedPreferences "kavach")

enum class ControllerButton(val label: String, val assignable: Boolean = true) {
    CROSS("Cross"), CIRCLE("Circle"), SQUARE("Square"), TRIANGLE("Triangle"),
    L1("L1"), R1("R1"), L2("L2 (brake / reverse)", false), R2("R2 (throttle)", false),
    L3("L3"), R3("R3"), DPAD_UP("D-pad up"), DPAD_DOWN("D-pad down"), DPAD_LEFT("D-pad left"), DPAD_RIGHT("D-pad right"),
    CREATE("Create"), OPTIONS("Options"), PS("PS button"),
}

enum class ActionType {
    NONE, ESTOP, RELAY_TOGGLE, RELAY_MOMENTARY, COMMAND, SPEED_UP, SPEED_DOWN, ALL_RELAYS_OFF, OPEN_CONSOLE;
    companion object { fun of(s: String): ActionType? = entries.firstOrNull { it.name == s } }
}

data class ButtonAction(val type: ActionType, val index: Int = 0)

data class CommandSlot(val label: String, val text: String) {
    val isUsable get() = label.isNotBlank() && text.isNotEmpty()
}

data class AppSettings(
    val mapping: Map<ControllerButton, ButtonAction> = DEFAULT_MAPPING,
    val relayNames: List<String> = DEFAULT_RELAY_NAMES,
    val commands: List<CommandSlot> = DEFAULT_COMMANDS,
    val deadzone: Float = 0.15f,
    val triggerDeadzone: Float = 0.05f,
    val defaultSpeedLimit: Int = 50,
    val speedStep: Int = 10,
    val startEngaged: Boolean = true,
    val releaseHoldMs: Int = 2000,
    val rumbleOnEstop: Boolean = true,
    val hapticButtons: Boolean = true,
    val baudRate: Int = 115200,
) {
    companion object {
        const val RELAYS = 4
        const val COMMAND_SLOTS = 6
        const val MAX_COMMAND_LEN = 40
        val DEFAULT_RELAY_NAMES = listOf("Headlights", "Strobe", "AUX 1", "AUX 2")
        val DEFAULT_MAPPING: Map<ControllerButton, ButtonAction> = mapOf(
            ControllerButton.TRIANGLE to ButtonAction(ActionType.ESTOP),
            ControllerButton.R1 to ButtonAction(ActionType.SPEED_UP),
            ControllerButton.L1 to ButtonAction(ActionType.SPEED_DOWN),
            ControllerButton.DPAD_UP to ButtonAction(ActionType.RELAY_TOGGLE, 0),
            ControllerButton.DPAD_LEFT to ButtonAction(ActionType.RELAY_TOGGLE, 1),
            ControllerButton.DPAD_DOWN to ButtonAction(ActionType.RELAY_TOGGLE, 2),
            ControllerButton.DPAD_RIGHT to ButtonAction(ActionType.RELAY_TOGGLE, 3),
            ControllerButton.CIRCLE to ButtonAction(ActionType.COMMAND, 0),
            ControllerButton.CREATE to ButtonAction(ActionType.OPEN_CONSOLE),
        )
        val DEFAULT_COMMANDS = listOf(
            CommandSlot("Status", "?"), CommandSlot("Relays off", "X"),
            CommandSlot("", ""), CommandSlot("", ""), CommandSlot("", ""), CommandSlot("", ""),
        )

        /** null = valid, otherwise the reason it can't be sent. */
        fun validateCommand(text: String): String? = when {
            text.isEmpty() -> "Command is empty"
            text.length > MAX_COMMAND_LEN -> "Max $MAX_COMMAND_LEN characters"
            text.any { it == '$' || it == '*' || it == '\n' || it == '\r' } -> "\$, * and line breaks are not allowed"
            text.any { it.code > 126 } -> "ASCII characters only"
            else -> null
        }
    }
}

class SettingsStore(context: Context) {
    private val prefs = context.getSharedPreferences("kavach", Context.MODE_PRIVATE)
    @Volatile var value: AppSettings = load()
        private set

    @Synchronized
    fun update(block: (AppSettings) -> AppSettings) {
        value = block(value)
        prefs.edit().putString(KEY, toJson(value).toString()).apply()
    }

    /** Merge the known keys of a JSON patch (from the HUD settings page). */
    fun patch(p: JSONObject) = update { cur ->
        val o = toJson(cur)
        p.keys().forEach { k -> if (k != "mapping") o.put(k, p.get(k)) }
        fromJson(o)
    }

    private fun load(): AppSettings {
        val raw = prefs.getString(KEY, null) ?: return AppSettings()
        return try { fromJson(JSONObject(raw)) } catch (_: Exception) { AppSettings() }
    }

    fun toJson(s: AppSettings): JSONObject = JSONObject().apply {
        put("mapping", JSONObject().apply {
            s.mapping.forEach { (b, a) -> put(b.name, JSONObject().put("type", a.type.name).put("index", a.index)) }
        })
        put("relayNames", JSONArray(s.relayNames))
        put("commands", JSONArray().apply { s.commands.forEach { put(JSONObject().put("label", it.label).put("text", it.text)) } })
        put("deadzone", s.deadzone.toDouble())
        put("triggerDeadzone", s.triggerDeadzone.toDouble())
        put("defaultSpeedLimit", s.defaultSpeedLimit)
        put("speedStep", s.speedStep)
        put("startEngaged", s.startEngaged)
        put("releaseHoldMs", s.releaseHoldMs)
        put("rumbleOnEstop", s.rumbleOnEstop)
        put("hapticButtons", s.hapticButtons)
        put("baudRate", s.baudRate)
    }

    private fun fromJson(o: JSONObject): AppSettings {
        val d = AppSettings()
        val mapping = o.optJSONObject("mapping")?.let { m ->
            buildMap {
                m.keys().forEach { key ->
                    val btn = ControllerButton.entries.firstOrNull { it.name == key } ?: return@forEach
                    val a = m.optJSONObject(key) ?: return@forEach
                    val type = ActionType.of(a.optString("type")) ?: return@forEach
                    if (type != ActionType.NONE && btn.assignable) put(btn, ButtonAction(type, a.optInt("index", 0)))
                }
            }
        } ?: d.mapping
        val relayNames = o.optJSONArray("relayNames")?.let { arr ->
            List(AppSettings.RELAYS) { i -> arr.optString(i, d.relayNames[i]).ifBlank { d.relayNames[i] }.take(20) }
        } ?: d.relayNames
        val commands = o.optJSONArray("commands")?.let { arr ->
            List(AppSettings.COMMAND_SLOTS) { i ->
                val c = arr.optJSONObject(i)
                if (c == null) CommandSlot("", "") else CommandSlot(c.optString("label").take(18), c.optString("text").take(AppSettings.MAX_COMMAND_LEN))
            }
        } ?: d.commands
        return AppSettings(
            mapping = mapping, relayNames = relayNames, commands = commands,
            deadzone = o.optDouble("deadzone", d.deadzone.toDouble()).toFloat().coerceIn(0.05f, 0.5f),
            triggerDeadzone = o.optDouble("triggerDeadzone", d.triggerDeadzone.toDouble()).toFloat().coerceIn(0f, 0.3f),
            defaultSpeedLimit = o.optInt("defaultSpeedLimit", d.defaultSpeedLimit).coerceIn(10, 100),
            speedStep = o.optInt("speedStep", d.speedStep).coerceIn(5, 25),
            startEngaged = o.optBoolean("startEngaged", d.startEngaged),
            releaseHoldMs = o.optInt("releaseHoldMs", d.releaseHoldMs).coerceIn(500, 5000),
            rumbleOnEstop = o.optBoolean("rumbleOnEstop", d.rumbleOnEstop),
            hapticButtons = o.optBoolean("hapticButtons", d.hapticButtons),
            baudRate = o.optInt("baudRate", d.baudRate),
        )
    }

    private companion object { const val KEY = "settings_v3" }
}

// ================================================================================================
// serial log (heartbeats in a small separate ring so they never push real messages out)

class ConsoleLog(private val mainCap: Int = 4000, private val beatCap: Int = 300) {
    private class Entry(val id: Long, val time: Long, val dir: String, val text: String)
    private val main = ArrayDeque<Entry>()
    private val beats = ArrayDeque<Entry>()
    private var nextId = 0L
    private val fmt = SimpleDateFormat("HH:mm:ss.SSS", Locale.US)

    fun add(dir: String, text: String) {
        val clean = text.trimEnd('\r', '\n')
        val beat = dir != "SYS" && Proto.isHeartbeat(clean)
        synchronized(this) {
            val e = Entry(nextId++, System.currentTimeMillis(), dir, clean)
            val ring = if (beat) beats else main
            ring.addLast(e)
            if (ring.size > (if (beat) beatCap else mainCap)) ring.removeFirst()
        }
    }

    fun sys(text: String) = add("SYS", text)

    /** Newest 600 entries as JSON. */
    fun snapshotJson(includeHeartbeat: Boolean): String = synchronized(this) {
        val all = if (!includeHeartbeat) main.toList() else (main + beats).sortedBy { it.id }
        val arr = JSONArray()
        all.takeLast(600).forEach {
            arr.put(JSONObject().put("id", it.id).put("time", fmt.format(Date(it.time))).put("dir", it.dir).put("text", it.text))
        }
        arr.toString()
    }

    fun clear() = synchronized(this) { main.clear(); beats.clear() }
}

// ================================================================================================
// USB serial (Nucleo ST-LINK virtual COM port = CDC-ACM), no external library

class UsbSerialLink(
    private val context: Context,
    private val console: ConsoleLog,
    private val baudRate: () -> Int,
    private val onLine: (String) -> Unit,
) {
    enum class Status(val label: String) {
        NO_DEVICE("No board connected"), NEED_PERMISSION("Waiting for USB permission"),
        CONNECTING("Connecting"), CONNECTED("Connected"), ERROR("Connection error"),
    }

    data class State(val status: Status = Status.NO_DEVICE, val device: String = "", val detail: String = "") {
        val connected get() = status == Status.CONNECTED
    }

    private val usb = context.getSystemService(Context.USB_SERVICE) as UsbManager
    private val main = Handler(Looper.getMainLooper())
    private val writer = Executors.newSingleThreadExecutor()
    @Volatile var state = State()
        private set

    @Volatile private var conn: UsbDeviceConnection? = null
    @Volatile private var epOut: UsbEndpoint? = null
    private var claimed = listOf<UsbInterface>()
    private var device: UsbDevice? = null
    @Volatile private var reader: Thread? = null
    private var permissionAsked: UsbDevice? = null

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(ctx: Context, intent: Intent) {
            when (intent.action) {
                ACTION_PERMISSION -> scan()
                UsbManager.ACTION_USB_DEVICE_ATTACHED -> main.postDelayed({ scan() }, 300)
                UsbManager.ACTION_USB_DEVICE_DETACHED -> {
                    if (conn != null) console.sys("USB device detached")
                    close(Status.NO_DEVICE, "")
                    main.postDelayed({ scan() }, 300)
                }
            }
        }
    }

    fun start() {
        val filter = IntentFilter().apply {
            addAction(ACTION_PERMISSION)
            addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
        }
        ContextCompat.registerReceiver(context, receiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        scan()
    }

    private fun isCdc(dev: UsbDevice) = (0 until dev.interfaceCount).any {
        val c = dev.getInterface(it).interfaceClass
        c == UsbConstants.USB_CLASS_COMM || c == UsbConstants.USB_CLASS_CDC_DATA
    }

    /** ST-LINK (STMicroelectronics) first, then any CDC-ACM serial device. */
    private fun findDevice(): UsbDevice? {
        val all = usb.deviceList.values
        return all.firstOrNull { it.vendorId == ST_VID && isCdc(it) } ?: all.firstOrNull { isCdc(it) }
    }

    /** Looks for a board and connects (asking for permission if needed). */
    fun scan() {
        main.post {
            if (conn != null) return@post
            val dev = findDevice()
            if (dev == null) {
                state = State(Status.NO_DEVICE)
                return@post
            }
            val name = dev.productName ?: "USB %04X:%04X".format(dev.vendorId, dev.productId)
            if (!usb.hasPermission(dev)) {
                state = State(Status.NEED_PERMISSION, name)
                if (permissionAsked != dev) {
                    permissionAsked = dev
                    val flags = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
                    val pi = PendingIntent.getBroadcast(context, 0, Intent(ACTION_PERMISSION).setPackage(context.packageName), flags)
                    usb.requestPermission(dev, pi)
                }
                return@post
            }
            open(dev, name)
        }
    }

    /** Forget an earlier refused permission request and try again. */
    fun retry() {
        permissionAsked = null
        if (conn == null) scan()
    }

    private fun open(dev: UsbDevice, name: String) {
        state = State(Status.CONNECTING, name)
        var comm: UsbInterface? = null
        var data: UsbInterface? = null
        var inEp: UsbEndpoint? = null
        var outEp: UsbEndpoint? = null
        for (i in 0 until dev.interfaceCount) {
            val itf = dev.getInterface(i)
            if (itf.interfaceClass == UsbConstants.USB_CLASS_COMM && comm == null) comm = itf
            if (itf.interfaceClass == UsbConstants.USB_CLASS_CDC_DATA && data == null) {
                var a: UsbEndpoint? = null
                var b: UsbEndpoint? = null
                for (e in 0 until itf.endpointCount) {
                    val ep = itf.getEndpoint(e)
                    if (ep.type != UsbConstants.USB_ENDPOINT_XFER_BULK) continue
                    if (ep.direction == UsbConstants.USB_DIR_IN) a = ep else b = ep
                }
                if (a != null && b != null) { data = itf; inEp = a; outEp = b }
            }
        }
        if (data == null || inEp == null || outEp == null) {
            state = State(Status.ERROR, name, "no CDC data interface")
            return
        }
        val c = usb.openDevice(dev)
        if (c == null) {
            state = State(Status.ERROR, name, "openDevice failed")
            return
        }
        val claim = listOfNotNull(comm, data)
        if (!claim.all { c.claimInterface(it, true) }) {
            c.close()
            state = State(Status.ERROR, name, "interface busy")
            return
        }
        val commId = (comm ?: data).id
        val baud = baudRate()
        val coding = byteArrayOf(
            (baud and 0xFF).toByte(), ((baud shr 8) and 0xFF).toByte(), ((baud shr 16) and 0xFF).toByte(), ((baud shr 24) and 0xFF).toByte(),
            0, 0, 8, // 1 stop bit, no parity, 8 data bits
        )
        c.controlTransfer(0x21, 0x20, 0, commId, coding, coding.size, 1000) // SET_LINE_CODING
        c.controlTransfer(0x21, 0x22, 0x03, commId, null, 0, 1000)          // SET_CONTROL_LINE_STATE: DTR + RTS
        conn = c
        epOut = outEp
        claimed = claim
        device = dev
        val input = inEp
        val t = Thread({ readLoop(c, input) }, "kavach-usb-rx")
        reader = t
        t.start()
        state = State(Status.CONNECTED, name, "$baud baud")
        console.sys("Connected to $name @ $baud baud")
    }

    private fun readLoop(c: UsbDeviceConnection, ep: UsbEndpoint) {
        val buf = ByteArray(max(64, ep.maxPacketSize))
        val line = StringBuilder()
        var errors = 0
        while (conn === c) {
            val n = c.bulkTransfer(ep, buf, buf.size, 200)
            if (n > 0) {
                errors = 0
                val lines = ArrayList<String>()
                for (i in 0 until n) {
                    when (val ch = (buf[i].toInt() and 0xFF).toChar()) {
                        '\n' -> { lines += line.toString(); line.setLength(0) }
                        '\r' -> Unit
                        else -> if (line.length < 1024) line.append(ch)
                    }
                }
                for (l in lines) if (l.isNotEmpty()) onLine(l)
            } else if (n < 0 && device != null && !usb.deviceList.values.contains(device)) {
                if (++errors > 3) {
                    main.post { if (conn === c) { console.sys("Serial device gone"); close(Status.NO_DEVICE, ""); main.postDelayed({ scan() }, 1000) } }
                    return
                }
            }
        }
    }

    /** Thread-safe, non-blocking write of one line (already terminated). */
    fun send(line: String) {
        val c = conn ?: return
        val ep = epOut ?: return
        console.add("OUT", line)
        writer.execute {
            val b = line.toByteArray(Charsets.US_ASCII)
            try { c.bulkTransfer(ep, b, b.size, 200) } catch (_: Exception) { }
        }
    }

    private fun close(status: Status, detail: String) {
        val c = conn
        conn = null
        epOut = null
        reader = null
        if (c != null) {
            claimed.forEach { try { c.releaseInterface(it) } catch (_: Exception) { } }
            try { c.close() } catch (_: Exception) { }
        }
        claimed = listOf()
        device = null
        state = State(status, state.device, detail)
    }

    private companion object {
        const val ACTION_PERMISSION = "com.kavach.c2console.USB_PERMISSION"
        const val ST_VID = 0x0483
    }
}

// ================================================================================================
// controller (DualSense: Android 12+ standard gamepad mapping)

data class PadState(
    val connected: Boolean = false, val name: String = "",
    val lx: Float = 0f, val ly: Float = 0f, val rx: Float = 0f, val ry: Float = 0f, val l2: Float = 0f, val r2: Float = 0f,
    val pressed: Set<ControllerButton> = emptySet(), val batteryPct: Int? = null,
)

data class ButtonEvent(val button: ControllerButton, val down: Boolean)

class GamepadManager(context: Context) {
    private val input = context.getSystemService(Context.INPUT_SERVICE) as InputManager
    @Volatile var state = PadState()
        private set
    var onButton: (ButtonEvent) -> Unit = {}
    var onConnection: (Boolean, String) -> Unit = { _, _ -> }
    private var deviceId = -1
    private val pressed = LinkedHashSet<ControllerButton>()

    private val listener = object : InputManager.InputDeviceListener {
        override fun onInputDeviceAdded(id: Int) = refreshDevice()
        override fun onInputDeviceRemoved(id: Int) = refreshDevice()
        override fun onInputDeviceChanged(id: Int) = refreshDevice()
    }

    fun start() {
        input.registerInputDeviceListener(listener, Handler(Looper.getMainLooper()))
        refreshDevice()
    }

    private fun isPad(dev: InputDevice?): Boolean {
        if (dev == null || dev.isVirtual) return false
        val s = dev.sources
        return (s and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD || (s and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
    }

    private fun refreshDevice() {
        val dev = InputDevice.getDeviceIds().asSequence().mapNotNull { InputDevice.getDevice(it) }.firstOrNull { isPad(it) }
        if (dev == null) {
            if (deviceId != -1 || state.connected) disconnected()
            return
        }
        if (dev.id != deviceId) claim(dev)
    }

    private fun claim(dev: InputDevice) {
        if (dev.id == deviceId) return
        val was = state.connected
        deviceId = dev.id
        state = state.copy(connected = true, name = dev.name ?: "Controller")
        refreshBattery()
        if (!was) onConnection(true, state.name)
    }

    private fun disconnected() {
        deviceId = -1
        val wasPressed = synchronized(pressed) { pressed.toList().also { pressed.clear() } }
        wasPressed.forEach { onButton(ButtonEvent(it, false)) }
        state = PadState()
        onConnection(false, "")
    }

    /** Zero sticks/triggers and release every button (events may have gone to another window). */
    fun resetInputs() {
        val wasPressed = synchronized(pressed) { pressed.toList().also { pressed.clear() } }
        wasPressed.forEach { onButton(ButtonEvent(it, false)) }
        state = state.copy(lx = 0f, ly = 0f, rx = 0f, ry = 0f, l2 = 0f, r2 = 0f, pressed = emptySet())
    }

    fun refreshBattery() {
        if (Build.VERSION.SDK_INT < 31) return
        val dev = InputDevice.getDevice(deviceId) ?: return
        val pct = try {
            val bs = dev.batteryState
            if (bs.isPresent && !bs.capacity.isNaN()) (bs.capacity * 100).toInt() else null
        } catch (_: Throwable) { null }
        state = state.copy(batteryPct = pct)
    }

    private fun setButton(b: ControllerButton, down: Boolean) {
        val changed = synchronized(pressed) { if (down) pressed.add(b) else pressed.remove(b) }
        if (!changed) return
        state = state.copy(pressed = synchronized(pressed) { pressed.toSet() })
        onButton(ButtonEvent(b, down))
    }

    /** @return true if the event was a controller event (consumed). */
    fun onKeyEvent(e: KeyEvent): Boolean {
        val dev = e.device
        if (!isPad(dev)) return false
        val btn = keyToButton(e.keyCode) ?: return KeyEvent.isGamepadButton(e.keyCode) // swallow unknown pad buttons (B = Back!)
        claim(dev!!)
        when (e.action) {
            KeyEvent.ACTION_DOWN -> if (e.repeatCount == 0) setButton(btn, true)
            KeyEvent.ACTION_UP -> setButton(btn, false)
        }
        return true
    }

    fun onMotionEvent(e: MotionEvent): Boolean {
        if ((e.source and InputDevice.SOURCE_JOYSTICK) != InputDevice.SOURCE_JOYSTICK) return false
        if (e.action != MotionEvent.ACTION_MOVE) return false
        val dev = e.device ?: return false
        if (!isPad(dev)) return false
        claim(dev)
        fun axis(a: Int): Float {
            val range = dev.getMotionRange(a, e.source) ?: return 0f
            val v = e.getAxisValue(a)
            return if (abs(v) > range.flat) v else 0f
        }
        val l2 = max(axis(MotionEvent.AXIS_LTRIGGER), axis(MotionEvent.AXIS_BRAKE)).coerceIn(0f, 1f)
        val r2 = max(axis(MotionEvent.AXIS_RTRIGGER), axis(MotionEvent.AXIS_GAS)).coerceIn(0f, 1f)
        state = state.copy(
            lx = axis(MotionEvent.AXIS_X), ly = axis(MotionEvent.AXIS_Y),
            rx = axis(MotionEvent.AXIS_Z), ry = axis(MotionEvent.AXIS_RZ), l2 = l2, r2 = r2,
        )
        // D-pad arrives as a hat on most controllers: turn it into buttons
        if (dev.getMotionRange(MotionEvent.AXIS_HAT_X, e.source) == null) return true
        val hx = e.getAxisValue(MotionEvent.AXIS_HAT_X)
        val hy = e.getAxisValue(MotionEvent.AXIS_HAT_Y)
        setButton(ControllerButton.DPAD_LEFT, hx < -0.5f)
        setButton(ControllerButton.DPAD_RIGHT, hx > 0.5f)
        setButton(ControllerButton.DPAD_UP, hy < -0.5f)
        setButton(ControllerButton.DPAD_DOWN, hy > 0.5f)
        return true
    }

    /** [amplitude] 1..255. */
    fun rumble(ms: Long = 250, amplitude: Int = VibrationEffect.DEFAULT_AMPLITUDE) {
        val dev = InputDevice.getDevice(deviceId) ?: return
        try {
            val effect = VibrationEffect.createOneShot(ms, amplitude)
            if (Build.VERSION.SDK_INT >= 31) {
                val vm = dev.vibratorManager
                if (vm.vibratorIds.isNotEmpty()) vm.vibrate(CombinedVibration.createParallel(effect))
            } else {
                @Suppress("DEPRECATION")
                val v = dev.vibrator
                if (v.hasVibrator()) v.vibrate(effect)
            }
        } catch (_: Throwable) { }
    }

    private fun keyToButton(code: Int): ControllerButton? = when (code) {
        KeyEvent.KEYCODE_BUTTON_A -> ControllerButton.CROSS
        KeyEvent.KEYCODE_BUTTON_B -> ControllerButton.CIRCLE
        KeyEvent.KEYCODE_BUTTON_X -> ControllerButton.SQUARE
        KeyEvent.KEYCODE_BUTTON_Y -> ControllerButton.TRIANGLE
        KeyEvent.KEYCODE_BUTTON_L1 -> ControllerButton.L1
        KeyEvent.KEYCODE_BUTTON_R1 -> ControllerButton.R1
        KeyEvent.KEYCODE_BUTTON_L2 -> ControllerButton.L2
        KeyEvent.KEYCODE_BUTTON_R2 -> ControllerButton.R2
        KeyEvent.KEYCODE_BUTTON_THUMBL -> ControllerButton.L3
        KeyEvent.KEYCODE_BUTTON_THUMBR -> ControllerButton.R3
        KeyEvent.KEYCODE_BUTTON_SELECT -> ControllerButton.CREATE
        KeyEvent.KEYCODE_BUTTON_START -> ControllerButton.OPTIONS
        KeyEvent.KEYCODE_BUTTON_MODE -> ControllerButton.PS
        KeyEvent.KEYCODE_DPAD_UP -> ControllerButton.DPAD_UP
        KeyEvent.KEYCODE_DPAD_DOWN -> ControllerButton.DPAD_DOWN
        KeyEvent.KEYCODE_DPAD_LEFT -> ControllerButton.DPAD_LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> ControllerButton.DPAD_RIGHT
        else -> null
    }
}

// ================================================================================================
// control engine (EOD_v1 ControlEngine): controller -> `$CTL` 20 Hz, protocol lines -> state

data class ControlState(
    /** Operator E-stop (latched): △, the on-screen button or the console. */
    val operatorEstop: Boolean,
    /** Who engaged it: OPERATOR (controller / HUD screen), CONSOLE, AUTO (start-up / board connect). */
    val estopReason: String = "AUTO",
    val releaseProgress: Float = 0f,
    val relays: List<Boolean> = List(AppSettings.RELAYS) { false },
    val speedLimit: Int,
    val stickX: Int = 0, val stickY: Int = 0, val throttle: Int = 0, val brake: Int = 0, val camPan: Int = 0, val camTilt: Int = 0,
    /** Controller connected, app focused, no E-stop, not assigning a button. */
    val driveEnabled: Boolean = false,
    val captureTarget: ButtonAction? = null,
    val captureLabel: String = "",
    val identity: String = "",
)

class ControlEngine(private val tabletBattery: () -> Int?) {
    private val exec = Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "kavach-engine") }
    private val link get() = Kavach.link
    private val pad get() = Kavach.gamepad
    private val settings get() = Kavach.settings

    /** Pushes the state JSON to the UI (set by the activity). */
    @Volatile var pusher: ((String) -> Unit)? = null

    // ---- everything below is touched on the engine thread only ----
    var state = ControlState(operatorEstop = settings.value.startEngaged, speedLimit = settings.value.defaultSpeedLimit)
    var role = Role.UNKNOWN
    var tlm: Telemetry? = null
    var holdSource = 0          // 0 none, 1 controller button, 2 on-screen button
    var lastHelloMs = 0L
    private var holdStartMs = 0L
    private var tabletBatteryPct: Int? = null
    private val toasts = ArrayList<JSONObject>()
    private var toastId = 0L
    private var openConsoleSeq = 0
    private var wasConnected = false
    private var ctlReady = false
    private var roleSetMs = 0L
    private var lastPingMs = 0L
    private var lastScanMs = 0L
    private var lastBatteryMs = -60_000L
    private var lastNak = ""
    private var lastNakMs = 0L
    private var repeatAction: ButtonAction? = null
    private var repeatNextMs = 0L
    private var wasStandby = false
    private var warnedStandby = false
    private var tickN = 0L

    private enum class Haptic(val ms: Long, val amp: Int) {
        TICK(25, 90), ON(70, 220), OFF(45, 130), LIMIT(160, 255), COMMAND(60, 170), STANDBY(350, 255), UNLOCK(180, 200),
    }

    private fun haptic(h: Haptic) {
        if (settings.value.hapticButtons) pad.rumble(h.ms, h.amp)
    }

    /** Run on the engine thread (from the UI / bridge / other threads). */
    fun ui(block: ControlEngine.() -> Unit) {
        exec.execute { try { block() } catch (_: Throwable) { } }
    }

    fun start() {
        exec.scheduleAtFixedRate({ try { tick() } catch (_: Throwable) { } }, 0, TICK_MS, TimeUnit.MILLISECONDS)
    }

    // ---------------------------------------------------------------- serial in

    /** Called from the USB reader thread. */
    fun onLine(raw: String) {
        Kavach.console.add("IN", raw)
        ui { handleLine(raw) }
    }

    private fun handleLine(raw: String) {
        val line = Proto.parse(raw) ?: return
        when (line.type) {
            "ID" -> {
                val kv = line.kv()
                assignRole(roleOf(kv["role"]))
                state = state.copy(identity = "${kv["fw"] ?: "?"} v${kv["ver"] ?: "?"}")
            }
            "TLM" -> {
                val t = Telemetry.parse(line.kv(), SystemClock.elapsedRealtime())
                if (t.role != Role.UNKNOWN && t.role != role) assignRole(t.role)
                if (!ctlReady) {
                    val bits = t.outputsSent ?: 0
                    state = state.copy(relays = List(AppSettings.RELAYS) { (bits shr it) and 1 == 1 })
                    ctlReady = true
                }
                tlm = t
                checkStandby(t)
            }
            "ACK" -> if (line.fields.getOrNull(0) == "CMD") {
                if (line.fields.getOrNull(1) == "ok") toast("Command delivered", "OK") else toast("Command NOT delivered", "ERROR")
            }
            "EVT" -> if (line.fields.getOrNull(0) == "AIR") {
                val air = AirRates.label(line.fields.getOrNull(2)?.toIntOrNull())
                when (line.fields.getOrNull(1)) {
                    "ok" -> toast("Radio now $air", "OK")
                    "rollback" -> toast("New radio setting failed: rolled back to $air", "WARN")
                    "fallback" -> toast("Link silent: radio back to default $air", "WARN")
                    else -> toast("Radio change failed (still $air)", "ERROR")
                }
            }
            "NAK" -> {
                val why = line.fields.joinToString(",")
                val now = SystemClock.elapsedRealtime()
                if (why != lastNak || now - lastNakMs > 3000) {
                    val hint = if (why == "ctl") " (flash firmware v4 on both boards)" else ""
                    toast("Board rejected a message: $why$hint", "WARN")
                }
                lastNak = why
                lastNakMs = now
            }
        }
    }

    private fun checkStandby(t: Telemetry) {
        if (!t.rxValid) return
        if (t.standby && !wasStandby) {
            toast("STANDBY: robot locked after inactivity", "ERROR"); haptic(Haptic.STANDBY)
        } else if (!t.standby && wasStandby) {
            toast("Unlocked: drive ready", "OK"); haptic(Haptic.UNLOCK)
        }
        wasStandby = t.standby
        val left = t.standbyInS
        if (!t.standby && left != null && left in 1..30) {
            if (!warnedStandby) {
                warnedStandby = true
                toast("Standby in $left s: move any control to stay ready", "WARN"); haptic(Haptic.COMMAND)
            }
        } else if (left == null || left > 30) {
            warnedStandby = false
        }
    }

    private fun roleOf(s: String?) = when (s) { "TX" -> Role.TX; "RX" -> Role.RX; else -> Role.UNKNOWN }

    private fun assignRole(r: Role) {
        if (r == role) return
        role = r
        roleSetMs = SystemClock.elapsedRealtime()
        if (r == Role.UNKNOWN) return
        ctlReady = false
        if (settings.value.startEngaged && !state.operatorEstop) state = state.copy(operatorEstop = true, estopReason = "AUTO")
        toast("Connected to ${if (r == Role.TX) "TRANSMITTER" else "RECEIVER (direct USB control)"}", "OK")
    }

    // ---------------------------------------------------------------- main tick (20 Hz)

    private fun tick() {
        val now = SystemClock.elapsedRealtime()
        val connected = link.state.connected
        if (connected != wasConnected) {
            wasConnected = connected
            role = Role.UNKNOWN
            tlm = null
            ctlReady = false
            lastHelloMs = 0
        }
        if (!connected && now - lastScanMs > 3000) {
            lastScanMs = now
            link.scan()
        }
        updateHold(now)
        updateRepeat(now)
        updateDrive()
        if (connected) {
            if (role == Role.UNKNOWN) {
                if (now - lastHelloMs >= 500) {
                    lastHelloMs = now
                    link.send(Proto.build("HELLO"))
                }
            } else {
                if (!ctlReady && now - roleSetMs > 1500) ctlReady = true // older firmware without "tout"
                if (ctlReady) sendCtl()
                else if (now - lastPingMs >= 250) { lastPingMs = now; link.send(Proto.build("PING")) }
            }
        }
        if (now - lastBatteryMs > 15_000) {
            lastBatteryMs = now
            pad.refreshBattery()
            tabletBatteryPct = tabletBattery()
        }
        // 10 Hz, 20 Hz while an E-stop release is being held (smooth progress for the controller hold)
        if (++tickN % 2 == 0L || holdSource != 0) push(now)
    }

    private fun stick(x: Float, y: Float, dz: Float): Pair<Int, Int> {
        val mag = min(1f, hypot(x, y))
        if (mag <= dz) return 0 to 0
        val k = ((mag - dz) / (1f - dz)) / mag
        return (x * k * 100f).toInt().coerceIn(-100, 100) to (-y * k * 100f).toInt().coerceIn(-100, 100)
    }

    private fun trigger(v: Float, dz: Float): Int = if (v <= dz) 0 else (((v - dz) / (1f - dz)) * 100f).roundToInt().coerceIn(0, 100)

    private fun updateDrive() {
        val s = settings.value
        val gp = pad.state
        val st = state
        val enabled = role != Role.UNKNOWN && gp.connected && Kavach.foreground && !st.operatorEstop && st.captureTarget == null
        val next = if (enabled) {
            val (x, y) = stick(gp.lx, gp.ly, s.deadzone)
            val (px, py) = stick(gp.rx, gp.ry, s.deadzone)
            st.copy(stickX = x, stickY = y, throttle = trigger(gp.r2, s.triggerDeadzone), brake = trigger(gp.l2, s.triggerDeadzone),
                camPan = px, camTilt = py, driveEnabled = true)
        } else {
            // Not driving: drive-enable off. The receiver can only brake to a stop.
            st.copy(stickX = 0, stickY = 0, throttle = 0, brake = 0, camPan = 0, camTilt = 0, driveEnabled = false)
        }
        if (next != st) state = next
    }

    private fun sendCtl() {
        val st = state
        var outs = 0
        st.relays.forEachIndexed { i, on -> if (on) outs = outs or (1 shl i) }
        val emg = if (st.operatorEstop) 1 else 0
        val en = if (st.driveEnabled) 1 else 0
        link.send(Proto.build("CTL,${st.stickX},${st.stickY},${st.throttle},${st.brake},${st.speedLimit},$emg,$outs,${st.camPan},${st.camTilt},$en"))
    }

    private fun sendCtlNow() {
        if (role != Role.UNKNOWN && ctlReady && link.state.connected) sendCtl()
    }

    // ---------------------------------------------------------------- buttons / actions

    fun onButton(ev: ButtonEvent) {
        if (!ev.button.assignable) return // R2 / L2 are read as analog triggers
        val action = settings.value.mapping[ev.button]
        if (state.captureTarget != null) {
            // The E-stop button keeps working while assigning; it can't be captured.
            if (action?.type == ActionType.ESTOP) { perform(action, ev.down, fromButton = true); return }
            if (ev.down) completeCapture(ev.button)
            return
        }
        if (action != null) perform(action, ev.down, fromButton = true)
    }

    fun perform(a: ButtonAction, down: Boolean, fromButton: Boolean) {
        val s = settings.value
        when (a.type) {
            ActionType.ESTOP -> {
                val src = if (fromButton) 1 else 2
                if (down) {
                    if (!state.operatorEstop) engage("OPERATOR") else beginHold(src)
                } else if (holdSource == src) cancelHold()
            }
            ActionType.RELAY_TOGGLE -> if (down) toggleRelay(a.index)
            ActionType.RELAY_MOMENTARY -> setRelay(a.index, down)
            ActionType.COMMAND -> if (down) {
                val slot = s.commands.getOrNull(a.index)
                if (slot == null || !slot.isUsable) toast("Command slot ${a.index + 1} is empty", "WARN")
                else { sendCommand(slot.text, slot.label); haptic(Haptic.COMMAND) }
            }
            ActionType.SPEED_UP, ActionType.SPEED_DOWN -> {
                if (down) {
                    stepLimit(a)
                    repeatAction = a
                    repeatNextMs = SystemClock.elapsedRealtime() + REPEAT_DELAY_MS
                } else if (repeatAction == a) repeatAction = null
            }
            ActionType.ALL_RELAYS_OFF -> if (down) allRelaysOff()
            ActionType.OPEN_CONSOLE -> if (down) { openConsoleSeq++; haptic(Haptic.TICK) }
            ActionType.NONE -> Unit
        }
    }

    fun engage(reason: String) {
        repeatAction = null
        holdSource = 0
        if (state.operatorEstop) return
        state = state.copy(operatorEstop = true, estopReason = reason, releaseProgress = 0f)
        updateDrive()
        sendCtlNow()
        pushNow() // the UI shows it now, not on the next 100 ms push
        if (settings.value.rumbleOnEstop) pad.rumble(450)
        toast(if (reason == "CONSOLE") "E-STOP ENGAGED (console)" else "E-STOP ENGAGED", "ERROR")
    }

    fun release(fromConsole: Boolean = false) {
        holdSource = 0
        if (!state.operatorEstop) return
        state = state.copy(operatorEstop = false, releaseProgress = 0f)
        sendCtlNow()
        pushNow()
        if (settings.value.rumbleOnEstop) pad.rumble(120)
        toast(if (fromConsole) "E-stop released on the console: let go of R2 to re-arm drive" else "E-stop released: let go of R2 to re-arm drive", "OK")
    }

    fun beginHold(src: Int) {
        holdSource = src
        holdStartMs = SystemClock.elapsedRealtime()
    }

    fun cancelHold() {
        holdSource = 0
        state = state.copy(releaseProgress = 0f)
    }

    private fun updateHold(now: Long) {
        if (holdSource == 0) return
        if (!state.operatorEstop) { cancelHold(); return }
        val p = (now - holdStartMs).toFloat() / settings.value.releaseHoldMs
        if (p >= 1f) release() else state = state.copy(releaseProgress = p)
    }

    private fun toggleRelay(i: Int) {
        if (i !in 0 until AppSettings.RELAYS) return
        state = state.copy(relays = state.relays.toMutableList().also { it[i] = !it[i] })
        sendCtlNow()
        haptic(if (state.relays[i]) Haptic.ON else Haptic.OFF)
    }

    private fun setRelay(i: Int, on: Boolean) {
        if (i !in 0 until AppSettings.RELAYS || state.relays[i] == on) return
        state = state.copy(relays = state.relays.toMutableList().also { it[i] = on })
        sendCtlNow()
        haptic(if (on) Haptic.ON else Haptic.OFF)
    }

    private fun allRelaysOff() {
        state = state.copy(relays = List(AppSettings.RELAYS) { false })
        sendCtlNow()
        haptic(Haptic.OFF)
        toast("All lights / AUX OFF", "INFO")
    }

    /** @return true if the limit changed. */
    fun changeLimit(delta: Int): Boolean = setLimit(state.speedLimit + delta)

    fun setLimit(n: Int): Boolean {
        val v = n.coerceIn(10, 100)
        if (v == state.speedLimit) return false
        state = state.copy(speedLimit = v)
        return true
    }

    private fun stepLimit(a: ButtonAction) {
        val step = settings.value.speedStep
        val changed = changeLimit(if (a.type == ActionType.SPEED_UP) step else -step)
        haptic(if (changed) Haptic.TICK else Haptic.LIMIT)
        if (!changed) repeatAction = null // at 10 % / 100 %: stop repeating
    }

    private fun updateRepeat(now: Long) {
        val a = repeatAction ?: return
        if (now < repeatNextMs) return
        repeatNextMs = now + REPEAT_INTERVAL_MS
        stepLimit(a)
    }

    fun sendCommand(text: String, label: String) {
        AppSettings.validateCommand(text)?.let { toast(it, "WARN"); return }
        if (!link.state.connected) { toast("No board connected", "WARN"); return }
        if (role == Role.UNKNOWN) { toast("Board not identified yet", "WARN"); return }
        link.send(Proto.build("CMD,$text"))
        toast("Sent “$label” ${if (role == Role.TX) "→ receiver" else "(receiver, USB)"}", "INFO")
    }

    fun requestAir(air: Int, pwr: Int) {
        if (role != Role.TX || !link.state.connected) { toast("Radio settings need the TRANSMITTER connected", "WARN"); return }
        link.send(Proto.build("AIR,$air,$pwr"))
        toast("Switching radio to ${AirRates.label(air)}: the robot stops briefly", "INFO")
    }

    private fun completeCapture(button: ControllerButton) {
        val target = state.captureTarget ?: return
        val label = state.captureLabel
        settings.update { it.copy(mapping = it.mapping + (button to target)) }
        state = state.copy(captureTarget = null, captureLabel = "")
        toast("${button.label} → $label", "OK")
    }

    fun toast(text: String, level: String) {
        toasts += JSONObject().put("id", ++toastId).put("text", text).put("level", level)
    }

    // ---------------------------------------------------------------- state -> UI

    private fun pushNow() = push(SystemClock.elapsedRealtime())

    private fun push(now: Long) {
        val p = pusher ?: return
        val st = state
        val ls = link.state
        val gp = pad.state
        val o = JSONObject()
        o.put("available", true)
        o.put("link", JSONObject().put("status", ls.status.name).put("label", ls.status.label).put("device", ls.device).put("detail", ls.detail))
        o.put("role", role.name)
        o.put("tlm", tlm?.toJson(now) ?: JSONObject.NULL)
        o.put("ctl", JSONObject().apply {
            put("operatorEstop", st.operatorEstop); put("estopReason", st.estopReason); put("releaseProgress", st.releaseProgress.toDouble())
            put("relays", JSONArray(st.relays)); put("speedLimit", st.speedLimit)
            put("stickX", st.stickX); put("stickY", st.stickY); put("throttle", st.throttle); put("brake", st.brake)
            put("camPan", st.camPan); put("camTilt", st.camTilt); put("driveEnabled", st.driveEnabled)
            put("capture", st.captureTarget?.let { JSONObject().put("type", it.type.name).put("index", it.index) } ?: JSONObject.NULL)
            put("captureLabel", st.captureLabel); put("identity", st.identity)
        })
        o.put("pad", JSONObject().apply {
            put("connected", gp.connected); put("name", gp.name)
            put("lx", gp.lx.toDouble()); put("ly", gp.ly.toDouble()); put("rx", gp.rx.toDouble()); put("ry", gp.ry.toDouble())
            put("l2", gp.l2.toDouble()); put("r2", gp.r2.toDouble())
            put("pressed", JSONArray(gp.pressed.map { it.name })); put("batteryPct", gp.batteryPct ?: JSONObject.NULL)
        })
        o.put("settings", settings.toJson(settings.value))
        o.put("tabletBattery", tabletBatteryPct ?: JSONObject.NULL)
        o.put("foreground", Kavach.foreground)
        o.put("openConsole", openConsoleSeq)
        o.put("toasts", JSONArray(toasts.toList()))
        toasts.clear()
        p(o.toString())
    }

    companion object {
        const val TICK_MS = 50L
        const val REPEAT_DELAY_MS = 400L    // hold this long before auto-repeat starts
        const val REPEAT_INTERVAL_MS = 150L // then one step every 150 ms
    }
}
