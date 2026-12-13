# mora-ui-layout

Pure-Mora responsive Flexbox/Box layout solver with CSS-like style properties (`LayoutStyle`), DPI scaling (`dpi_scale`, `scale_box`), and responsive breakpoints (`breakpoint_name`).

## Usage

```mora
import "packages/ui/ui-layout/src/ui_layout.mr"

fn main() {
    let parent = style_row(12.0, 16.0)
    let sidebar = style_box(240.0, 0.0)
    let content = style_flex(1.0)
    let boxes = compute_flex(1280.0, 720.0, parent, [sidebar, content], ["sidebar", "content"])
    print(boxes[1].w)
}
```
