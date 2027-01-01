# StatkyTransfer

宿主机端的 StatkyOS 文件传输工具，Tauri 2 + Rust 后端 + 独立 HTML/CSS/JS 界面。

## 使用

直接双击 `../StatkyTransfer.exe`，或运行构建脚本：

```powershell
./tools/build-transfer.ps1
```

应用启动后会自动使用上次共享的文件夹（首次为 Downloads）并在 `0.0.0.0:8765` 启动 HTTP 服务。也可以：

- 把文件夹或文件拖进窗口，直接切换共享目录
- 在界面中点击“选择文件夹”、修改端口、启动 / 停止服务
- 复制虚拟机地址 `http://10.0.2.2:<端口>`（VMware NAT）或局域网地址
- 在 StatkyOS 中打开 工具 → 传输，点击刷新后下载

命令行也支持：

```powershell
./tools/StatkyTransfer.exe "D:\要发送的文件夹" --port 8765
```

## HTTP 协议

与 `tools/transfer_server.py` 保持兼容：

- `GET /list` → 每行 `id|size|文件名\n`，按文件名排序（不区分大小写）
- `GET /get?id=N&off=X&len=Y` → 读取文件分片，单次最多 262144 字节
- `GET /` → 服务信息

## 开发

```powershell
cd tools/StatkyTransfer/src-tauri
cargo check
cd ..
npx --yes @tauri-apps/cli@2.13.1 build --no-bundle
```

界面资源位于 `dist/`，通过 `tauri.conf.json` 的 `frontendDist` 内嵌进可执行文件。
