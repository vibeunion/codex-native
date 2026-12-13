// JSON-RPC 2.0 newline-delimited client for codex-native's opt-in CNX_UI_TEST_SOCK / CNX_UI_TEST_ADDR bridge.

import net from "node:net";

export class DesktopUiDriverClient {
  constructor({ socketPath, host, port, authToken } = {}) {
    this.socketPath = socketPath || null;
    this.host = host || "127.0.0.1";
    this.port = port || null;
    this.authToken = authToken || null;
    this.nextId = 1;
  }

  async call(method, params = {}, timeoutMs = 30000) {
    const id = this.nextId++;
    const payload = {
      jsonrpc: "2.0",
      id,
      method,
      params,
    };
    if (this.authToken) {
      payload.auth_token = this.authToken;
    }
    const line = `${JSON.stringify(payload)}\n`;

    return new Promise((resolve, reject) => {
      const sock = this.socketPath
        ? net.createConnection({ path: this.socketPath })
        : net.createConnection({ host: this.host, port: this.port });

      let settled = false;
      let buf = "";
      const timer = setTimeout(() => {
        if (!settled) {
          settled = true;
          sock.destroy();
          reject(new Error(`UI RPC '${method}' timed out after ${timeoutMs}ms`));
        }
      }, timeoutMs);

      sock.setEncoding("utf8");
      sock.once("error", (err) => {
        if (!settled) {
          settled = true;
          clearTimeout(timer);
          reject(err);
        }
      });

      sock.once("connect", () => {
        sock.write(line);
      });

      sock.on("data", (chunk) => {
        buf += chunk;
        const nl = buf.indexOf("\n");
        if (nl === -1) return;
        const firstLine = buf.slice(0, nl).trim();
        if (!settled) {
          settled = true;
          clearTimeout(timer);
          sock.end();
          try {
            const resp = JSON.parse(firstLine);
            if (resp.error) {
              reject(
                new Error(
                  `UI RPC '${method}' failed (${resp.error.code}): ${resp.error.message}`,
                ),
              );
            } else {
              resolve(resp.result);
            }
          } catch (err) {
            reject(
              new Error(`Invalid JSON-RPC reply for '${method}': ${err.message}`),
            );
          }
        }
      });
    });
  }

  async waitForReady(timeoutMs = 25000) {
    const deadline = Date.now() + timeoutMs;
    let lastErr = null;
    while (Date.now() < deadline) {
      try {
        const res = await this.call("ui/ping", {}, 2500);
        if (res?.ok) return res;
      } catch (err) {
        lastErr = err;
      }
      await new Promise((r) => setTimeout(r, 180));
    }
    throw new Error(
      `Desktop UI test driver did not become ready within ${timeoutMs}ms: ${lastErr?.message || "unknown"}`,
    );
  }
}
