# Windows steps: eframe's glow (OpenGL) renderer for #405, fork branches `wintest/405-glow` + `wintest/405-glow-steps`

Measurement only, never for a PR. The user approved this test, including adding en-US for the input-language test
(zh-Hant-TW stays first) and removing it at the end. Results to `E:\soundcraft2026\results\glow-405\`.
The user is not needed at the PC: all input is SendInput / control-port automation. The console session must be the
unlocked, active desktop (SendInput does nothing on a locked or disconnected session).

Test scope: **UI/renderer only** (no audio path). Build only; `cargo test -p soundcraft` optional.

## What the code head does
`wintest/405-glow` = `c17fb1f2e33b6bb5d34e89948f40982dd3aac438`, one commit on `main` `35dcf1d4` (the head of the
earlier #405 Windows measurements, so the numbers compare):
- eframe's `glow` feature on for the Windows app. `SOUNDCRAFT_RENDERER=glow` -> `options.renderer = Renderer::Glow`
  (OpenGL through glutin/WGL on the window itself). Unset: wgpu as on main (DX12 only; `WGPU_BACKEND` overrides).
- One startup line names the renderer actually used:
  `Renderer in use: glow (OpenGL 4.x, vendor info: ...)` or `Renderer in use: wgpu backend=Dx12|Gl adapter=... ...`.
  With `RUST_LOG=info,egui_glow=debug` (the harness sets it) egui_glow adds `opengl version / renderer / vendor`.
- Mac check at this head (glow enabled there temporarily): glow starts, logs `opengl renderer: Apple M4 Pro`,
  screenshots and the rename field work; glow vs Metal screenshots: 1.3-1.5 % of pixels differ, max channel delta 3.
- Glow cannot use WARP (WARP is a Direct3D device). On a PC without DirectX 12 glow uses the GPU vendor's OpenGL
  driver, which is the point of the test; with no vendor OpenGL driver at all, Windows' GDI Generic OpenGL 1.1 is
  refused by egui_glow (needs 2.0+), so glow would not start there.

## Build (Developer PowerShell)
```
git fetch fork wintest/405-glow wintest/405-glow-steps
git switch -C wt-405-glow fork/wintest/405-glow
git log -1 --format=%H        # expect c17fb1f2e33b6bb5d34e89948f40982dd3aac438
cargo build --release -p soundcraft
mkdir E:\soundcraft2026\results\glow-405 -Force
copy target\release\soundcraft.exe E:\soundcraft2026\results\glow-405\sc-glow.exe
git switch --detach fork/wintest/405-glow-steps   # the harness; the exe above is already built
```
This was not cross-compiled on the Mac (ring's C code needs the MSVC headers); if the build fails, report the error
verbatim and stop.

## Input-language setup (same procedure as tonight's #405 IME test)
1. Save the start state: `Get-WinUserLanguageList | Export-Clixml E:\soundcraft2026\results\glow-405\langlist-start.xml`
   and print it (`LanguageTag`, `InputMethodTips` per entry). The pre-tonight original is
   `results\ime-405\langlist-before.xml`; tonight's notes say en-US is still installed.
2. If en-US is not in the list, add it at the end (zh-Hant-TW stays first), as tonight. Print the list again.
3. Record (do not change) the hotkey setting: `Get-ItemProperty "HKCU:\Keyboard Layout\Toggle"` (Language Hotkey
   1 = Left Alt+Shift switches the input language). If Alt+Shift is not enabled, keep it as is and report: the
   Alt+Shift presses then switch nothing, and only the Win+Space switches count.

## Run (one script, about 25 minutes)
```
powershell -ExecutionPolicy Bypass -File wintest-tools\glow405\run_glow.ps1
```
Per run, `glow405.py run` (stdlib Python only):
- Fresh `SOUNDCRAFT_CONFIG_DIR` (`<run>\cfg`), the update proxy (`127.0.0.1:9`), `RUST_LOG=info,egui_glow=debug`,
  and only the renderer variable of that run: DX12 none, glow `SOUNDCRAFT_RENDERER=glow`, wgpu-GL `WGPU_BACKEND=gl`.
- **Startup**: ms from process start to the first answered control call (`ui.inspect`), and to the window showing.
- **Screenshots**: window in front, cursor parked at the screen corner, `ui.theme` dark -> `shot-dark.png`, light ->
  `shot-light.png` (`ui.screenshot`, the renderer's own frame), then back to dark.
- **Windows and modules**: every top-level and message-only window of the process with its thread id, class, title,
  visibility; which are on a thread other than the main window's; loaded GL / D3D modules (opengl32, nvoglv64,
  d3d12, dxgi, ...).
- **Idle CPU** (same method as before: 20 s settle, 15 one-second samples, % of all logical CPUs): in front (focused,
  cursor outside), covered (a maximized Tk window on top with the focus), minimized.
- **IME test** (not in the A2 run): `track.new`, then an injected double-click on the track's name plate opens
  Rename Track (the harness checks `ui.inspect` `dialog == rename_track`); the window is brought to the front, then
  20x Win+Space and 10x Alt+Shift by SendInput, ~1.5 s apart, with three letters typed as virtual keys (through the
  IME) between switches. A monitor thread logs every second the main thread's HKL (`GetKeyboardLayout`),
  `IsHungAppWindow`, a control round trip on a second connection, and the CPU -> `ime.json`. Escape at the end.
- **Event 1002** (Application log, since the run started) and every WARN/ERROR/panic line of the logs.
- `result.json` per run; at the end the pixel diffs (`diffs-*.txt`, red-on-grey `diff-vs-A-*.png` when any pixel
  differs) and `summary-*.md`.

Watch the first run's console: if `rename: dialog did not open` appears, or `ime.hkl_changes_seen` is 0 although
`sent` is true, stop and report (the click target or the input path is wrong; do not improvise a manual test).

## Restore (always, also after a failure)
1. Set the language list back to the pre-tonight original in `results\ime-405\langlist-before.xml` with the same
   method that worked tonight (en-US removed, zh-Hant-TW first, its input methods as before).
2. Verify: `Get-WinUserLanguageList` matches `langlist-before.xml` entry by entry (`LanguageTag`, `InputMethodTips`);
   print both. The hotkey value is unchanged from setup step 3.
3. Close any leftover `soundcraft` / Tk window. Nothing else was changed.

## PASS criteria
1. **Proof of renderer**: G's log has `Renderer in use: glow` and egui_glow's `opengl renderer: NVIDIA GeForce GT
   1030...`; its modules include `opengl32.dll` and `nvoglv64.dll`. A says `backend=Dx12` + the GT 1030, L
   `backend=Gl`. (Report whether `d3d12.dll` / `dxgi.dll` are loaded in G; not a fail by itself.)
2. **Idle CPU, glow**: front and covered <= 1 % and no more than DX12's figure + 0.3 points; minimized <= 0.2 %.
3. **Startup, glow**: first answered control call within DX12's + 500 ms (report all three).
4. **Look**: G vs A, same size, `differ_gt8 == 0` in dark and light (small sub-8 rounding like the Mac's 1-2 % of
   pixels at delta <= 3 is fine). Compare with the A2 vs A noise floor. Any delta > 8: attach the diff PNG's bbox and
   describe what differs.
5. **IME, each of G, L, A**: 30 switches sent; `hkl_changes_seen` >= 20 (two HKL values: zh-TW and en-US);
   `hung_samples == 0`, `rt_fail == 0`, `rt_max_ms < 1000`; process alive at the end; no Event 1002; no panic.
6. **Restore** verified as above.

## Report back (end with `GLOW DONE`)
1. The build SHA and any build warnings/errors.
2. `summary-*.md` and `diffs-*.txt` verbatim; per run the `Renderer in use` and `opengl ...` lines.
3. For G (and L): the window list (hwnd, thread id, class, title, visible, message-only), marking every window on a
   helper thread. Is there any hidden window on a helper thread in glow (glutin's own, NVIDIA's)?
4. Per renderer the IME summary (HKL values, changes, hung, rt max/median, CPU mean) and Event 1002 output.
5. The idle CPU table: renderer x {front, covered, minimized}, with the 15 samples.
6. Every WARN/ERROR line, and the restore check output.
7. Copy the whole `results\glow-405\` folder as usual.
