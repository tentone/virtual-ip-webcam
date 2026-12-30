# Virtual IP Webcam

Use an HTTP MJPEG camera as a Linux webcam. The default source is
`http://192.168.0.20:8080/video`. The app reads one stream and can preview
it while sending raw YUY2 video to a v4l2loopback device. It does not record
video or change the camera's settings.

## Run on Ubuntu

On x86-64 Linux with AVX2, install [rustup](https://rustup.rs) with stable Rust.
On Ubuntu 26.04, install the build and runtime dependencies with

```sh
sudo apt install build-essential git pkg-config libgtk-4-dev libadwaita-1-dev libgstreamer1.0-dev gstreamer1.0-plugins-base gstreamer1.0-plugins-good
make run
```

The first build compiles Rattle from source and can take several hours. **Preview** works without a kernel
module. Click **Stop** before editing the controls or starting webcam output.

## Enable webcam output

Check for the driver with `modinfo v4l2loopback`. If missing, install
`v4l2loopback-dkms` and your running kernel's headers. With the module
unloaded and video number 10 free, run once per boot in a terminal

```sh
sudo modprobe v4l2loopback video_nr=10 card_label=IP-Webcam exclusive_caps=1
```

If the module is already loaded, use its existing device. Run
`grep . /sys/class/video4linux/video*/name` to see device names.
Enter the corresponding path (e.g. `/dev/video10`) in **Loopback device**.
Your user needs write access to the device.

1. Enter the camera's IPv4 address, port and stream path. Only plain HTTP
   multipart MJPEG is supported. Use a trusted network.
2. Choose output size, frame rate, clockwise rotation and mirroring.
   Scaling preserves the aspect ratio with borders. Frame rate conversion
   may drop or duplicate frames.
3. Click **Start webcam**, then select **IP-Webcam** in your video app.
   Reopen its camera picker if necessary. With exclusive capabilities,
   capture becomes available when the producer starts writing.
4. **Stop** or close the window to release the stream and device.

**Save settings** writes the controls to
`$XDG_CONFIG_HOME/virtual-ip-webcam/settings` (normally under `~/.config`).
Stream paths are stored in plain text. Avoid putting secrets in them.

## Development

The Rattle controller in [src/camera.rt](src/camera.rt) validates and saves
settings, checks loopback devices and builds GStreamer pipelines.
The Rust application uses [GTK 4 and libadwaita](src/main.rs) for the UI and
[GStreamer Rust bindings](src/stream.rs) for playback and webcam output.
Keep both native executables together in `build/`. The GUI runs `camera` as a
sibling process and sets the URL as a GStreamer property.

`make setup` checks out [Anthropic's Rattle source](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56)
in `.local/rattle`. It installs the musl target for the upstream nightly
and runs the [official bootstrap](https://github.com/anthropics/rattle/tree/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle#building-from-source)
without a prebuilt compiler. Allow 32 GiB of RAM and several hours.
The build log is `.local/bootstrap.log`. Some stages can be silent for an hour.
The controller uses the resulting compiler and standard library sources in
`--unproved` mode. No formal verification is claimed.

| Command | Purpose |
| --- | --- |
| `make gui` | Build just the Rust application |
| `make build` | Build both executables, bootstrapping Rattle if needed |
| `make run` | Build and launch the app |
| `make test` | Test settings, validation and pipeline generation |
| `make test-live` | Also exercise preview, rotation, mirroring and stop against the example camera |

The live test needs a graphical session. It uses temporary settings and
does not write to a webcam. Test real capture separately in a video app.
