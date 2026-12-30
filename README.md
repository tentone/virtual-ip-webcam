# Virtual IP Webcam

Use an HTTP MJPEG camera as a Linux webcam. This Rust app uses GTK 4 for the interface, GStreamer for video and v4l2loopback for webcam output.

![Virtual IP Webcam showing camera settings and preview controls](docs/screenshot.png)

## Run on Ubuntu

Install [Rust with rustup](https://rustup.rs/), then run these commands from the project directory.

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev \
  libgstreamer1.0-dev gstreamer1.0-plugins-base gstreamer1.0-plugins-good
cargo run --locked
```

Enter your camera's IP address, port and stream path. The default is `http://192.168.0.20:8080/video`. Choose a resolution and frame rate, then click **Preview**. Click **Stop** before changing settings or starting webcam output.

## Enable webcam output

If `modinfo v4l2loopback` reports a missing module, install it with `sudo apt install v4l2loopback-dkms`. To create `/dev/video10`, run this once per boot with the module unloaded and device number 10 free.

```sh
sudo modprobe v4l2loopback video_nr=10 card_label=IP-Webcam exclusive_caps=1
```

If you already have a loopback device, enter its path instead. Click **Start webcam**, then select **IP-Webcam** in your video app. Keep Virtual IP Webcam open while sharing.
