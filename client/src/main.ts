import { Application } from "pixi.js";
import "./style.css";

const canvas = document.querySelector<HTMLCanvasElement>("#preview")!;
const graphicsStatus = document.querySelector<HTMLElement>("#graphics-status")!;
const serverStatus = document.querySelector<HTMLElement>("#server-status")!;

async function checkGraphics() {
  const context = canvas.getContext("webgl2", { stencil: true });
  if (!context) {
    graphicsStatus.textContent = "このブラウザーでは利用できません";
    return;
  }

  try {
    const app = new Application();
    await app.init({
      canvas,
      context,
      preference: "webgl",
      preferWebGLVersion: 2,
      width: 160,
      height: 90,
      background: "#DDE7EF",
      autoStart: false,
      sharedTicker: false,
    });
    app.render();
    canvas.hidden = false;
    graphicsStatus.textContent = "描画できました";
  } catch (error) {
    console.error(error);
    graphicsStatus.textContent = "描画を初期化できませんでした";
  }
}

async function checkServer() {
  try {
    const response = await fetch("/healthz", { cache: "no-store" });
    serverStatus.textContent = response.ok ? "接続できました" : "準備中";
  } catch {
    serverStatus.textContent = "接続できませんでした";
  }
}

void checkGraphics();
void checkServer();
