# shellcheck shell=bash
# #434's preview (scripts/agents/preview.sh): a project with a 1% tolerance (its Settings tab's Tolerance field), and a
# build where a bar chart grew a 20 x 20 block on one bar (400 pixels, 0.26%: within tolerance, still shown) and a form
# gained a 60 x 60 badge (3,600 pixels, 2.3%: a change).
project acme/tolerance-preview
mcp update_project '{"project":"acme/tolerance-preview","max_changed":"1%"}' >/dev/null
work=$1
mkdir -p "$work/a/web" "$work/b/web"

# draw <file> chart|form [extra]: a 480 x 320 picture; `extra` adds the change.
draw() {
  draw_py <<'PY' "$@"
path, kind, extra = sys.argv[1], sys.argv[2], len(sys.argv) > 3
blank(480, 320, (248, 249, 252))
if kind == "chart":
    box(40, 280, 440, 282, (60, 64, 80))                      # axis
    for i, (bar, c) in enumerate(zip([120, 180, 90, 210, 150], [(79, 110, 247), (34, 160, 120)] * 3)):
        box(60 + i * 75, 280 - bar, 110 + i * 75, 280, c)
    if extra:
        box(285, 50, 305, 70, (79, 110, 247))                 # the fourth bar, 20 px taller in one corner
else:
    box(40, 30, 300, 50, (60, 64, 80))                        # a heading
    for i in range(4):                                        # labels and fields
        box(40, 80 + i * 55, 140, 92 + i * 55, (140, 146, 160))
        box(40, 98 + i * 55, 440, 124 + i * 55, (225, 228, 236))
    if extra:
        box(380, 20, 440, 80, (220, 60, 70))                  # a new badge
save_png(path)
PY
}
draw "$work/a/web/chart.png" chart
draw "$work/a/web/form.png" form
draw "$work/b/web/chart.png" chart extra
draw "$work/b/web/form.png" form extra

first=$(send main a000001 "$work/a")
approve "$first" || true
second=$(send main b000002 "$work/b")
echo "build #$second: web/chart changed 400 px (0.26%, within the 1% tolerance), web/form 3,600 px (2.3%, a change)."
echo "Tolerance field: /acme/tolerance-preview?tab=settings (below Threshold)"
open_at "/acme/tolerance-preview/builds/$second"
