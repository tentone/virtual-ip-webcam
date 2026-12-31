# Virtual IP Webcam

Use an HTTP MJPEG camera as a Linux webcam. This Rust app uses GTK 4 for the interface, GStreamer for video and v4l2loopback for webcam output.

![Virtual IP Webcam showing camera settings and preview controls](docs/screenshot.png)

## Install on Ubuntu

Download the `_amd64.deb` package from [GitHub Releases](https://github.com/tentone/virtual-ip-webcam/releases) for Ubuntu 24.04 or newer on Intel or AMD PCs. In the folder containing the downloaded package, run the following command.

```sh
sudo apt install ./virtual-ip-webcam_*_amd64.deb
```

Open **Virtual IP Webcam** from the applications menu or run `virtual-ip-webcam`. If `modinfo v4l2loopback` reports a missing driver, install it with `sudo apt install v4l2loopback-dkms`. Preview works without the driver.

## Use the webcam

1. Enter your camera's IP address, port and stream path. The default is `http://192.168.0.20:8080/video`.
2. Choose a resolution and frame rate. Click **Preview** to check the picture, then **Stop**.
3. Click **Start webcam** and approve the desktop prompt if asked. The app loads v4l2loopback automatically. If the driver is already loaded, select its existing device path.
4. Select **IP-Webcam** in your video app. **Preview** alone does not publish a camera.

## Login and tray

Click **Save settings**, then turn on **Start webcam at login**. At the next desktop login the app will start streaming with the saved settings. After a reboot, you may need to approve the driver prompt.

On desktops with a system tray, minimizing or closing the window keeps the camera running. Use the tray menu to show the window, stop streaming or quit. Launching the app again also restores the window. Without a tray, the window stays visible at login and closing it quits.

## Teams on Linux

Start the webcam before opening Teams. If **IP-Webcam** is missing under **Settings → Devices → Camera**, quit Teams completely, including its tray process, then reopen it. The app publishes to V4L2 and, when available, PipeWire through Ubuntu's `gstreamer1.0-pipewire` package.

## Build from source

Install [Rust with rustup](https://rustup.rs/), then run these commands from the project directory on Ubuntu.

```sh
sudo apt install build-essential pkg-config dpkg-dev libgtk-4-dev libadwaita-1-dev \
  libgstreamer1.0-dev gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-pipewire kmod pkexec
cargo run --locked
```

Run `make deb` to build a local package in `target/debian/`. Pushing a new tag such as `v1.2.3` triggers GitHub Actions to test the app and attach the package to the matching GitHub Release. Tags such as `v1.2.3-rc.1` create prereleases.
