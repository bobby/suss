# Failed Ready fixture: completion incorrectly treated as a pair

Actual exit101in57.054seconds with7,380unchanged inputs/HEAD99ae793a,
compiler379cf2c;0pass1fail56filtered. The original variant reaches mode3but wrongly
calls nth on suss.async/completion, which returns a future directly. The target
enters cleanup before any canonical cancellation request. The caller then exhausts
fuel while waiting for an actual Ready future. The entire failed Store is consumed
BEFORE native-only tracing:requested=false/ack=false, canonical drops0, all physical
backings/I/O consumed. No guest diagnostics/recovery/GC/replay occur after failure.
Three emitted artifacts (template/original Source/caller) do not establish Ready
acceptance. The distinct/observed successor variants are unreached. The corrected
command awaits the Source completion directly and retains its own raw qualification.
