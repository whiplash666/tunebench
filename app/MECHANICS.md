# Rules taken from the original (TunerStudioMS.jar)

The program is Java, so the "address" of a rule is a class and method inside the
jar (names are obfuscated in the original and quoted as they are). Read with the
Vineflower Java decompiler. The rules here are written in our own words; no code
from the original is in this app.

## .msq file

| Rule | Value | Where |
|---|---|---|
| Extension | `msq` | `W.aa` (field `c`), `TunerStudio.properties` |
| Layout | `bibliography`, `versionInfo`, `page` for program values then one per memory page, `settings`, `userComments` | `W.aa.a(G.R, String, W.A, List)` |
| Encoding | ISO-8859-1 | `W.aa.a(String, Document)` |
| `versionInfo` | `fileFormat="5.0"`, `nPages`, `signature`, URL-encoded `firmwareInfo` | `W.aa.a(G.R, String, W.A, List)` |
| `bibliography` | `author` (program, version), `writeDate`, `tuneComment` | same |
| Choices and text | written between double quotes | same; read back in `W.aa.a(G.R, Node, List, String, boolean)` |
| Numbers | rounded to 1e-7; Java notation, so `12.0`, and `1.0E-4` outside 1e-3 to 1e7 | writer in `W.aa.a` |
| Arrays | one line per row, indented 9 spaces, a space after each value, closing tag after 6 spaces | `bJ.Y.a(String[][])` |
| `rows` / `cols` | `rows` when the array holds more than one value, `cols` when it has more than one row | writer |

## Loading

| Rule | Value | Where |
|---|---|---|
| Temperature units differ | C to F: `v*9/5+32`; F to C: `(v-32)*5/9` | `W.aa.c`, `W.aa.d` |
| AFR / lambda differ | divide or multiply by 14.7 | `W.aa.e`, `W.aa.f` |
| Definition is chosen by | the signature string | `W.z`, `r.j` |
| Value outside limits | **kept**: the limit switch a setting would need is never turned on | `G.aM.a(G.Y, double[][])`, `G.F.I()` (no caller of its setter), `W.ab` |
| Array size differs | rescaled, blending between old cells | `W.aa.a(G.R, Node, …)`, `bJ.I.a(double[][], int, int)` |
| ... setting marked `noSizeMutation` | overlapping cells copied, others 0 | `bJ.I.b`, `W.ab` |
| `UNALLOCATED` filler of another size | not loaded | `W.aa.a(G.R, Node, …)` |

## Values on the engine computer

| Rule | Value | Where |
|---|---|---|
| Stored to shown | `(raw + translate) * scale` | `G.aM.j`, `G.aM.i` |
| Shown to stored | `round(value / scale - translate)` | `G.aM.a(G.Y, double[][])` |
| Highest allowed | `floor(hi / scale) * scale` | `G.aM.b(int)` |
| Lowest allowed | `(ceil(lo / scale - translate) + translate) * scale` | `G.aM.a(int)` |
| F32 values | limits used as written | same two methods |
| Editing a table cell past a limit | the cell takes the limit | `bv.bX.tableChanged` |

## Required fuel

| Rule | Value | Where |
|---|---|---|
| Calculator | `36e6 * CID * 4.27793e-5 / (cylinders * AFR * lb_per_hr) / 10` ms | `com.efiAnalytics.tuningwidgets.panels.an` |
| Unit conversion | cubic inches = cc / 16.38706; lb/hr = cc/min / 10.5 | same |
| Stored value | `shown * (alternate + 1) * divider / nInjectors` | `…panels.aF.b()`, `aF.c()` |
| Squirts | `divider = cylinders / squirts`; alternating needs an even number | `…panels.aF` |

## Table editing

`BinTableView` is `com.efiAnalytics.ui.BinTableView`.

| Rule | Value | Where |
|---|---|---|
| One step | `max(scale, 10^-digits)` of the table's setting | `bv.by` constructor, `G.aM.i(int)` |
| `.` or `q` / `,` or `w` | one step up / down | `BinTableView.processKeyBinding`, `r()`, `s()` |
| with Ctrl | 5 steps | `BinTableView.t()`, `u()` (field `Q` = 5) |
| with Shift | multiply by 1.05 / 0.95 | `BinTableView.v()`, `w()` (field `R` = 0.05) |
| `=`, `+`, `-`, `*` | ask for a number, then set, add, subtract, multiply | `BinTableView.L()`, `z()`, `F()`, `y()` |
| Adding | result rounded to 4 decimals | `BinTableView.a(double, double)` |
| Digits with several cells selected | applied to all of them as typed | `BinTableView.processKeyBinding`, `aB()` |
| `/` | blend from the four corners, by axis numbers | `BinTableView.B()`, `com.efiAnalytics.ui.fD.a` |
| `h` / `v` | blend each row / column between its ends | `BinTableView.C()`, `D()` |
| `s` smooth | `(1-k)*v + k/8 * sum of 8 neighbours`, a missing neighbour counts as `v`, all from the old values | `fD.a(s, int, int, float)` |
| Smoothing factor `k` | 0.7, changed by right-clicking Smooth | `BinTableView` field `X`, `com.efiAnalytics.ui.w` |
| `f` fill | top-left selected value, copied upward and to the right | `BinTableView.x()` |
| Cell colour | straight blend lowest → halfway → highest value of the table; all one value: white | `BinTableView.getCellRenderer`, private `a(double,…,Color)` |
| Colours | `#0071E0`, `#CCFFFF`, `#00FFFF` | `TunerStudio.properties`, applied in `bv.by` (also for 3D, `…panels.aP`) |
| White lettering | when r+g+b ≤ 320 and each ≤ 179 | `BinTableView.getCellRenderer` |

## Auto-tune (VE Analyze)

| Rule | Value | Where |
|---|---|---|
| Value a reading asks for | average of the cell and the table at the operating point, `* correction/100 * measured / target` | `bN.q.a(p)` |
| Correction below 50 | 100 is added (it is a ± figure) | same |
| Looking back | correction and table as they were one sensor delay earlier | same |
| Sensor delay, ms | low load 350 300 200; middle 250 150 100; high 200 70 40 (columns: low, middle, high rpm) | `com.efiAnalytics.ui.u.a(s)` |
| Delay axis middles | 0.3 × (lowest + highest rpm), 0.35 × (lowest + highest load) | same |
| Which cells | the four around the point, weight `(1-dx)*(1-dy)` | `bN.q.a(p)` |
| Running average | `(avg*(total+base) + value*w) / (total+base+w)`; total starts at base; first reading stands alone | `com.efiAnalytics.ui.b.a(Double, double)` |
| Reading refused | if the new average is more than 50 VE or 50 % from the start value | same, `com.efiAnalytics.ui.c` defaults |
| Cell change resistance (min change, min weight, base) | Very Easy 0 0 0.5; Easy 0 0 3; **Normal 0 0 5**; Hard 1 0.1 20; Very Hard 1 0.25 100 | `bN.a.e()` |
| Table updated every | 15 s (`applyPeriod`) | `bt.P`, `bt.s` |
| Filter: engine speed | below 500 rpm | `inc/ms2ExtraVeAnalyzeMaps.ini` `minRPMFilter` |
| Filter: coolant | below 71 °C (160 °F) | same, `minCltFilter` |
| Filter: flags | acceleration/deceleration, launch, spark cut, fuel cut, overrun (pulse width 0) | same |
| Filter: O2 sensor | outside 0.843–1.156 × 14.7 and a new extreme (or at the minimum), and 0.5 s after | `bN.f.a(aI, byte[])` |

### Which tables, channels and filters (from the definition file)

The original is Java, so the places below are class and method names.

| Rule | Value | Where |
|---|---|---|
| `veAnalyzeMap` columns | fuel table, target table, measured mixture channel, O2 correction channel, active condition | `W.ab` (`[VeAnalyze]` rows; `a(G.R, dn, String[])`) |
| Row splitting | on commas, spaces and tabs; quotes and braces hold together | `W.Q.c(String)` |
| Load and speed read for the fuel table | the channels its `xBins` / `yBins` name | `W.ab.a(G.R, dn, String[])`, `bt.n` constructor |
| Load and speed read for the target table | the target table's own channels, looked up with its own axes | same, `bN.q.a(p)` |
| No correction channel | correction is 100 | `bt.n.a(String, byte[])` |
| `filter =` row | name, label, channel, operator, value, adjustable; a reading is left out when `channel op value` | `W.ab.j(G.R, M)`, `bN.k.a(aI, byte[])` |
| Operators | `=`, `>`, `<`, `&` (all bits set), `>=`, `<=` | `G.aW.b(String)`, `bN.k` |
| `std_xAxisMin/Max`, `std_yAxisMin/Max` | leave out points beyond the table's edges | `bt.e.a(G.R, dn, aW, eT)` |
| Stuck O2 sensor filter | only when the definition lists `std_DeadLambda` | same |

A rusEFI definition names: `veTableTbl` (load `veTableYAxis`), target
`lambdaTable` (load `afrTableYAxis`), mixture `afrGasolineScale` (lambda × 14.7,
the scale of the target table), correction `Gego`; filters: rpm < 500,
coolant < 60 °C, throttle change > 50, battery < 12 V, throttle < 1 %. The app
reads these from the definition that is loaded, not from fixed numbers.
`std_Custom` and `std_Expression` filters are not applied.

## Datalog

| Rule | Value | Where |
|---|---|---|
| First lines | `"signature: firmware"`, `"Capture Date: …"` | `ac.n.a(R[])` |
| Then | names, units, one tab-separated row per record, ISO-8859-1 | `ac.c.a(R[], OutputStream)`, `a(OutputStream, byte[][])` |
| Marks | `MARK 001 - label - date` lines between rows | `ac.c` |

## Live readings (rusEFI and newer firmware)

| Rule | Value | Where |
|---|---|---|
| Message wrapping | 2-byte length, contents, CRC32, big-endian | `J.g.a(byte[])` |
| Reply status | high bit set = error (under-run 128, over-run 129, CRC 130, unknown 131, range 132, busy 133) | `J.f.b(byte[], byte[])` |

Waiting for the engine computer: the definition's `blockReadTimeout`
(6000 ms in the owner's rusEFI file) is how long the app now waits for each piece
of the live block; 400 ms, the app's own figure, when a file names none.

## Gauges

From `[GaugeConfigurations]` in `config/ecuDef/MS2Extra comms340t2.ini`
(min, max; low danger, low warning, high warning, high danger):
TPS 0–100; -1 1 90 100 · AFR 10–19.4; 12 13 15 16 · intake °C -40–110; -15 0 95 100 ·
pulse width 0–25.5; 1 1.2 20 25 · duty 0–100; high 85 90 · battery 7–21; 8 9 15 16 ·
O2 correction 50–150; 90 99 101 110 · warmup 100–150; high 101 105 ·
advance 0–50 · acceleration 50–150.
Engine speed, MAP and coolant limits are the owner's own settings there, so this
app's numbers for them are estimated.

## Projects

| Rule | Value | Where |
|---|---|---|
| A folder is one project | when it holds `projectCfg/project.properties` or `project.properties.bkup` | `aD.a.a(File)` |
| Damaged settings file | first line does not start `#Project`, or under 100 bytes: the `.bkup` is read | `aD.a.a(File, boolean)` |
| Tune file | `CurrentTune.msq` in the project folder | `aD.a.M()` |
| Definition file | `projectCfg/<ecuConfigFile>`, else `projectCfg/mainController.ini` | `aD.a.v()` |
| Other folders | `DataLogs`, `restorePoints`, `dashboard`, `inc`, `projectCfg` | `aD.a` |
| Open Project window | titled "Open Project", button "Select"; shows folders only; a project has its own icon and cannot be walked into | `com.efiAnalytics.ui.bZ.a`, `com.efiAnalytics.ui.cc`, `aO.fi` |

Opening a project therefore loads the tune and the definition together, with no
second choice for the person to make.

## Serial port

The original opens the port through the `jssc` package in its `lib` folder. The
addresses are in that package's `natives/linux_64/libjssc.so`. The deep engine
could not open this file, so it was read with the built-in decompiler and its
disassembly.

| Rule | Value | Where |
|---|---|---|
| Open | read and write, not the controlling terminal, then blocking; exclusive (`TIOCEXCL`) | `libjssc.so` `openPort` 0x69c0 |
| Format | 115200 baud by default, 8 data bits, 1 stop bit, no parity, no flow control | `aC.f` constructor, `aC.a.t()` |
| Terminal mode | raw, receiver on, modem lines ignored, `VMIN` = `VTIME` = 0; the hang-up-on-close flag is left as found | `libjssc.so` `setParams` 0x6d70 |
| DTR and RTS | lowered, then raised again by the port set-up | `aC.a.t()`; `setParams` 0x6d70 (`TIOCMGET`/`TIOCMSET` at 0x6ed4) |
| Close | exclusive mode released first | `libjssc.so` `closePort` 0x70f0 |

The app's serial library already opens the port the same way, apart from the DTR
and RTS step, which the app now does too.

## Opening the last project and going online

Original, read from the decompiled Java:

- At start `aO.du.i()` reopens the folder kept in `lastProjectPath` when the
  setting `loadLastProjectOnStart2` is on (its default, `r.a.cV`, is off; the
  start screen otherwise offers "Open Last Project"). Temporary folders are
  skipped.
- After opening a project, `aO.f.a(Window,String,boolean)` calls `aO.f.a(G.R)`,
  which goes online (`G.J.d()`); temporary projects do not.

Here:

- Started with nothing on the command line, the last opened project is reopened
  (always; there is no setting).
- Opening a Speeduino or rusEFI project waits offline and connects (reading
  only) as soon as it has a port: the one that last answered, else the
  project's `commPort`, else the only USB serial device. Never a built-in
  `ttyS` socket, and no guessing between two USB devices.
- A USB port that failed after opening is left alone until it is unplugged and
  plugged in again, because reopening it can restart the board. A port that
  would not open, and a Bluetooth (`rfcomm`) port, are tried again every five
  seconds. The plug button tries at once.
- Unlike the original, the app drops `TIOCEXCL` right after opening and keeps
  only a shared advisory lock. `rfcomm` holds a Bluetooth port open all the
  time, so a `TIOCEXCL` left by a killed program kept it "busy" until the
  adapter was replugged.
- Going offline by hand ends the waiting.

## Restore points

| Rule | Value | Where |
|---|---|---|
| Name | `<project>_yyyy-MM-dd_HH.mm.ss.msq` in `restorePoints`, local time | `r.j.a(aD.a, G.R)`, `bJ.Y.a(Date)`, `r.a` field `cz` |
| Made | after "save settings" | `aO.f.m()` (reason "User Requested Save of Settings") |
| Made | when the project is closed | `aO.f.g()` (reason "Project close") |
| Made | before loading another tune, and before taking the engine's values in a difference report | `aO.f.a(Frame, G.R, List)`, `aO.eL.d()`, `aO.eN.d()` |
| Skipped | when nothing changed since the newest copy (which must be over 4096 bytes); on by default (`skipRestorePointWhenNoChange`) | `aO.f.d(G.R, String)`, `r.a` |
| Folder limit | oldest copies are deleted above 10 MB (`maxRestorePointSpace`) | `r.j.a(File, double)`, `r.a` |

## Gauge drawing

Sizes are shares of the dial's radius unless said otherwise.

| Rule | Value | Where |
|---|---|---|
| Front page | 2 rows of 4; round gauge, sweep starts at 300 and covers 300 degrees | `com.efiAnalytics.apps.ts.dashboard.ae.a`, `default.gauge` |
| Colours | white face, black lettering, red needle, yellow warning and red danger arcs | `default.gauge` |
| Rim | 0.0695 of the width; scale edge at `0.983 - 2 * rim` | `default.gauge`, `renderers.AnalogGaugePainter.getOuterEdge` |
| Step between numbers | a tenth of the span's power of ten, doubled until numbers are 18 degrees apart | `AnalogGaugePainter.getMajorTickSpacing` |
| Numbers | whole when the top is above 2, else one decimal; above 999 trailing noughts are cut and `x1000` shown | `AnalogGaugePainter.drawNumbers` |
| Small ticks per number | 5 over 450 px, 4 over 325 px, 2, and 1 at 175 px or less | `AnalogGaugePainter.getNumberOfMinorTickPerMajor` |
| Title | two lines past 13 characters, broken at a space after the first third | `AnalogGaugePainter.drawStrings` |
| Red face | only when the value is above the high danger mark | `AnalogGaugePainter` current-state rule |
| Needle | may pass either end of the scale by 0.02 of it | `AnalogGaugePainter` |
| Needle movement | `(new*dt + old*60ms) / (dt + 60ms)`; jumps after 250 ms without a reading; the number under it is not eased | `com.efiAnalytics.apps.ts.dashboard.Gauge.updateSmoothedValue`, `getSmoothedValue` |
| Nothing connected | area shaded (64,64,64) at 160/255, grey box (210,210,210,239) "Not Connected" at a twelfth of the height | `z.b(Graphics)`, `aO.f` |
| Value while not connected | nought, or the nearest end of the scale | seen in the reference picture |
| Indicator lights | one row per 14 started (two once over 14); each row 0.031 of the area | `com.efiAnalytics.apps.ts.dashboard.ae.a` |
| The program's own lights | data logging and connection, added after the definition's | `I.d`, `I.e` |

## Where this app deliberately differs

- A rusEFI is written to only by "Burn to the engine computer" (not on every
  edit, as the original does); saving the file while online offers it. It reads the pages that have a burn command,
  changes only the settings that differ from the open tune, shows them and waits
  for a yes, saves what was there to `restorePoints` (`ECU_before_burn_*.msq`
  and the raw `.pages`), refuses while the engine turns, reads back what it
  wrote and only then burns. A Speeduino is still only read. The requests and
  page layout come from the definition file (`pageReadCommand`,
  `pageChunkWrite`, `burnCommand`, `pageIdentifier`, `pageSize`).
- `commandButton` rows: only component tests (`cmd_test_*`), the trigger
  stimulator and the stop buttons work, on a connected rusEFI of the tune's
  signature. The first test of a connection asks for consent; tests and the
  stimulator are not started while the engine turns. Resets, formatting,
  firmware updates and calibrations stay greyed out.
- Saving rewrites only changed values (plus author and date); the original
  rewrites the whole file. The previous file is kept as `.msq.bak`.
- With no definition file, values show under their internal names, have no
  limits, and choices cannot be changed.
- Multi-step undo in tables is this app's own.
- Auto-tune has no custom or table-edge filters (the original's default edges are
  the settings' own limits) and writes what it has when stopped.
- Auto-tune on an open `.msq` never writes to the engine. It reads a Speeduino or
  rusEFI and corrects the file's main fuel table. Because the engine goes on
  running its old table, every reading is judged against the table as it was when
  the session began, until "Loaded into engine: new session" is pressed.
- In that mode the target is the file's AFR or lambda table (the engine's own
  target if the file has none). Readings are skipped when the engine's reported
  fuel value is more than 5 from the file's (this app's own guard, can be
  switched off).
- It also keeps the guards of the practice engine (running, acceleration, rev
  limiter, fuel cut, stuck O2 sensor) even where the definition does not list
  them: they only leave more readings out.
- A Speeduino reports no load channel by these names, so the load axis is worked
  out from the file (and can be chosen on the screen).
- Datalog marks are added with F6, without a label. The trigger loggers, the
  all-channel log and starting the log by engine speed are on the log screen;
  times between logger buffers are not known and count as none.
- The screens are in Polish (`lang/pl.txt` for the app's own words,
  `lang/pl_definition.txt` for names from a definition file), with English in the
  Options menu until the app is closed. Only what is shown changes: values in the
  tune file, log column names and CSV files stay as the definition words them.
  Long help texts and names with no translation stay in English.
- The menus are dark and the button icons are drawn by this app.
- The project icon and the folder icon are drawn by this app. The Open Project
  window has no "new folder" or list/details buttons.
- A restore point is a copy of the tune file on disk (the original writes what it
  holds in memory, with a "Restore Point" comment). One is also made just before a
  save, so the file being replaced is never lost.
- This app never deletes a restore point, so the 10 MB limit is not applied: the
  folder may hold the person's only copy of an old tune.
- No restore point on connecting; the copy is made just before a burn.
- Lights and needle are drawn by this app, so shading differs slightly.

## Not from the original

The practice engine, its tune format (`.tune`), its starting tables and limits are
this app's own. Their numbers are invented.
