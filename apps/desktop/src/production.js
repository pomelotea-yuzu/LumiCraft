// FIX10 · 薄桌面入口：只装配并启动应用，业务状态与销毁由 app/start_desktop.js 持有。
import { startDesktop } from "./app/start_desktop.js";

await startDesktop();
