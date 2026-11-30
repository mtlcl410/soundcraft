"""Compare PortAudio's callback times (ADC/DAC/currentTime) with time.perf_counter on the UFX."""
import time, sounddevice as sd
UFX = "Fireface UFX (23693403)"; rows = []
def cb(i, o, f, t, s):
    o.fill(0); rows.append((time.perf_counter(), t.currentTime, t.inputBufferAdcTime, t.outputBufferDacTime))
with sd.Stream(device=(UFX, UFX), channels=(5, 2), samplerate=48000, dtype="float32", callback=cb, blocksize=64) as st:
    time.sleep(1.0); print("stream.time", st.time, "perf", time.perf_counter(), "latency", st.latency)
for r in rows[-3:]: print("perf %.6f cur %.6f adc %.6f dac %.6f | cur-perf %.6f adc-perf %.6f dac-perf %.6f" % (*r, r[1]-r[0], r[2]-r[0], r[3]-r[0]))
