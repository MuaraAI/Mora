# mora-raylib

Zero-GC 2D/3D game, windowing, and C-struct FFI bindings for [raylib](https://www.raylib.com/) in Mora.

## Quick Example

```mora
import "packages/native/raylib/src/raylib.mr"

fn main() {
    InitWindow(800, 450, "Mora + Raylib")
    SetTargetFPS(60)
    var x = 380
    var y = 200
    while !WindowShouldClose() {
        if IsKeyDown(KEY_RIGHT()) { x = x + 4 }
        if IsKeyDown(KEY_LEFT())  { x = x - 4 }
        BeginDrawing()
        ClearBackground(COLOR_RAYWHITE())
        DrawRectangle(x, y, 40, 40, COLOR_RED())
        DrawText("Zero-GC 60 FPS in Mora", 20, 20, 20, COLOR_DARKGRAY())
        EndDrawing()
    }
    CloseWindow()
}
```

Compile to a native binary:

```bash
mora build --native --lto --link raylib -o game main.mr
```
