// Mobile PWA Playwright browser verification steps (10-16) over cnx-relayd E2EE tunnel.
// Supports both offline mock mode and live OpenAI-compatible LLM mode (e.g. SenseNova).

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { pollUntil } from "./desktop-checks.mjs";
import { renewRelayLicense } from "./relay-admin.mjs";

export async function runMobilePwaChecks({
  browser,
  driver,
  sb,
  relayHttpUrl,
  adminSecret,
  proLicense,
  trialLicense,
  relayPairingUrl,
  liveCfg,
  recordCheck,
  captureMobileShot,
  captureDesktopShot,
}) {
  const llmTimeoutMs = liveCfg.enabled ? 75000 : 25000;
  const mobileContext = await browser.newContext({
    viewport: { width: 393, height: 852 },
    deviceScaleFactor: 2,
    isMobile: true,
    hasTouch: true,
  });
  const page = await mobileContext.newPage();

  await recordCheck(
    "10-mobile-pwa-e2ee-pair",
    "Playwright 手机真浏览器扫码配对、URL # 密钥抹除与 WebCrypto AES-256-GCM 握手",
    async () => {
      await page.goto(relayPairingUrl, { waitUntil: "domcontentloaded" });
      await page.waitForSelector("#app-shell:not(.hidden)", { timeout: 20000 });
      await page.waitForSelector("#ws-dot.ok", { timeout: 10000 });
      await page.waitForSelector("#hdr-e2ee-badge:not(.hidden)", {
        timeout: 5000,
      });

      const afterUrl = new URL(page.url());
      assert.equal(
        afterUrl.hash,
        "",
        "URL hash fragment containing E2EE key must be scrubbed from address bar",
      );

      const hostTitle = await page.locator("#host-lbl").textContent();
      assert.ok(hostTitle && hostTitle.includes("workspace"));

      const modelOptions = await page
        .locator("#model-sel option")
        .allTextContents();
      if (liveCfg.enabled) {
        assert.ok(
          modelOptions.includes(liveCfg.model),
          `Mobile model selector [${modelOptions.join(", ")}] must include ${liveCfg.model}`,
        );
      }

      const hostSnap = await driver.call("ui/snapshot");
      assert.equal(hostSnap.remote_control.paired_devices.length, 1);

      await captureMobileShot(
        page,
        "07-mobile-pwa-paired-e2ee",
        "手机 PWA 零信任 E2EE 盲中继配对成功主界面",
      );
      return {
        room: proLicense.quota.room_slug,
        urlHashScrubbed: afterUrl.hash === "",
        pairedDevicesOnHost: hostSnap.remote_control.paired_devices.length,
        mobileModelOptionsCount: modelOptions.length,
      };
    },
  );

  await recordCheck(
    "11-mobile-pwa-voice-whisper",
    "手机 PWA 加密上传音频调用桌面离线 Whisper 转写并发起远程对话",
    async () => {
      await page.waitForSelector("#whisper-btn:not(.hidden)", {
        timeout: 10000,
      });
      await page.setInputFiles("#voice-file-in", sb.wavPath);

      const transcribed = await pollUntil(
        "mobile whisper transcript populated",
        async () => {
          const val = await page.inputValue("#prompt-in");
          return val.includes("请检查当前工作区健康状态并汇报盲中继加密连接情况")
            ? val
            : null;
        },
      );

      if (liveCfg.enabled) {
        await page.fill(
          "#prompt-in",
          `${transcribed}（无需调用任何工具，直接用一句话回复“语音链路验证通过”即可）`,
        );
      }

      const beforeCount = await page.locator(".msg-assistant").count();
      await page.click("#send-btn");
      const replyText = await pollUntil(
        "mobile voice prompt reply",
        async () => {
          const texts = await page.locator(".msg-assistant").allTextContents();
          if (texts.length <= beforeCount) return null;
          const latest = String(texts[texts.length - 1] || "").trim();
          if (!latest) return null;
          if (liveCfg.enabled) {
            return latest.includes("语音") || latest.includes("通过") || latest.length >= 4
              ? latest
              : null;
          }
          return latest.includes("请检查当前工作区健康状态并汇报盲中继加密连接情况")
            ? latest
            : null;
        },
        { timeoutMs: llmTimeoutMs },
      );
      return {
        transcribedAndReplied: true,
        replyPreview: String(replyText).slice(0, 80),
      };
    },
  );

  await recordCheck(
    "12-mobile-pwa-multimodal-image",
    "手机 PWA 新建线程、Canvas 图片压缩预览条与多模态加密传图识图校验",
    async () => {
      await page.click("#new-thread-btn");
      await page.setInputFiles("#img-in", sb.pngPath);
      await page.waitForSelector("#img-strip:not(.hidden) .stage-item img", {
        timeout: 10000,
      });

      const visionPrompt = liveCfg.enabled
        ? "请直接用中文一句话描述这张图片的主体颜色与边框颜色（不要调用任何工具）。"
        : "请通过盲中继识别这张架构巡检截图";
      await page.fill("#prompt-in", visionPrompt);
      await page.click("#send-btn");

      await page.waitForSelector(".msg-user img.msg-thumb", { timeout: 20000 });
      const visionReply = await pollUntil(
        "mobile multimodal assistant response",
        async () => {
          const snap = await driver.call("ui/snapshot");
          if (!snap.any_executing && snap.run_error) {
            throw new Error(`Mobile vision turn failed: ${snap.run_error}`);
          }
          const texts = await page.locator(".msg-assistant").allTextContents();
          if (!texts.length) return null;
          const latest = String(texts[texts.length - 1] || "").trim();
          if (!latest) return null;
          if (liveCfg.enabled) {
            const hasColorWord = ["绿", "蓝", "紫", "青", "色", "边"].some((kw) =>
              latest.includes(kw),
            );
            return !snap.any_executing && hasColorWord ? latest : null;
          }
          return latest.includes("多模态识图验证通过") &&
            latest.includes("1 张加密图像附件")
            ? latest
            : null;
        },
        { timeoutMs: llmTimeoutMs },
      );

      await captureMobileShot(
        page,
        "08-mobile-pwa-multimodal-voice",
        "手机 PWA 多模态加密传图缩略图与识图响应",
      );
      return {
        multimodalVerified: true,
        visionReplyPreview: String(visionReply).slice(0, 100),
      };
    },
  );

  await recordCheck(
    "13-mobile-pwa-remote-approval",
    "手机 PWA 实时弹出工具审批卡片并远程点击「批准一次」放行桌面写入",
    async () => {
      const writePrompt = liveCfg.enabled
        ? "请立即调用 write_file 工具在当前工作区创建文件 notes/mobile_approved.md，content 参数填入 SenseNova-Mobile-Approved（不要调用其他工具）。"
        : "请从手机端远程触发写入审批 e2e-write:notes/mobile_approved.md";
      const prevAssistantCount = await page.locator(".msg-assistant").count();
      await page.fill("#prompt-in", writePrompt);
      await page.click("#send-btn");

      await page.waitForSelector(".approval-card button.success", {
        timeout: llmTimeoutMs,
      });
      await captureMobileShot(
        page,
        "09-mobile-pwa-tool-approval",
        "手机 PWA 远程工具风险审批卡片",
      );

      await page.click(".approval-card button.success");
      await pollUntil(
        "mobile approval card resolved",
        async () => {
          const cardCount = await page.locator(".approval-card").count();
          if (cardCount > 0) {
            await page.click(".approval-card button.success").catch(() => {});
            return null;
          }
          const snap = await driver.call("ui/snapshot");
          if (snap.any_executing) return null;
          if (snap.run_error) {
            throw new Error(`Mobile approved turn failed: ${snap.run_error}`);
          }
          const texts = await page.locator(".msg-assistant").allTextContents();
          if (liveCfg.enabled) {
            return texts.length > prevAssistantCount &&
              fs.existsSync(path.join(sb.wsDir, "notes", "mobile_approved.md"))
              ? true
              : null;
          }
          return texts.some((t) => t.includes("工具执行已完成"));
        },
        { timeoutMs: llmTimeoutMs },
      );

      const mobileApprovedFile = path.join(
        sb.wsDir,
        "notes",
        "mobile_approved.md",
      );
      assert.ok(fs.existsSync(mobileApprovedFile));
      const diskContent = fs.readFileSync(mobileApprovedFile, "utf8");
      if (liveCfg.enabled) {
        assert.ok(diskContent.includes("SenseNova-Mobile-Approved"));
      }
      return {
        approvedFromMobile: "notes/mobile_approved.md",
        bytesWritten: Buffer.byteLength(diskContent),
      };
    },
  );

  await recordCheck(
    "14-mobile-pwa-git-diff",
    "手机 PWA 切换工作区实时 Git Diff 着色视图校验",
    async () => {
      await page.click("#view-toggle-btn");
      await page.waitForSelector("#main-pane .diff-add", { timeout: 10000 });
      const diffText = await page.locator("#main-pane").textContent();
      assert.ok(diffText.includes("saturating_add"));
      await captureMobileShot(
        page,
        "10-mobile-pwa-git-diff",
        "手机 PWA 工作区 Git Diff 实时着色视图",
      );
      await page.click("#view-toggle-btn");
      return { diffRenderedOnMobile: true };
    },
  );

  await recordCheck(
    "15-relay-4002-quota-and-renew",
    "商业计费 4002 单帧/流量超限硬熔断、桌面续费提示横幅与 Webhook 1 秒续费恢复",
    async () => {
      await driver.call("ui/remote_configure", {
        relay_license_key: trialLicense.license_key,
        activate_relay: true,
        qr_channel: "relay_pro",
        refresh_qr: true,
      });
      const trialConnected = await pollUntil(
        "desktop connected to Trial license",
        async () => {
          const s = await driver.call("ui/snapshot");
          const rc = s.remote_control;
          return rc?.relay_state === "Connected" &&
            rc?.relay_quota?.room_slug === trialLicense.quota.room_slug
            ? rc
            : null;
        },
      );

      const trialUrlObj = new URL(trialConnected.active_pairing_url);
      const trialReloadUrl = `${trialUrlObj.origin}/?switch=trial${trialUrlObj.hash}`;
      await page.goto(trialReloadUrl, {
        waitUntil: "domcontentloaded",
      });
      await page.waitForSelector("#app-shell:not(.hidden)", {
        timeout: 20000,
      });

      await page.fill("#prompt-in", "超限流量压力测试-" + "A".repeat(28000));
      await page.click("#send-btn");

      await pollUntil("mobile receives 4002 quota toast", async () => {
        const toast = await page.locator("#composer-toast").textContent();
        return toast && toast.includes("4002") ? toast : null;
      });

      const desktopQuotaSnap = await pollUntil(
        "desktop transitions to QuotaExceeded billing state",
        async () => {
          const s = await driver.call("ui/snapshot");
          return s.remote_control?.relay_needs_billing === true
            ? s.remote_control
            : null;
        },
      );
      assert.equal(desktopQuotaSnap.relay_state, "QuotaExceeded");

      await captureMobileShot(
        page,
        "11-mobile-pwa-quota-4002",
        "手机 PWA 触发 4002 流量/单帧超限熔断提示",
      );
      await captureDesktopShot(
        driver,
        "12-desktop-quota-exceeded-banner",
        "桌面端设置页 4002 流量耗尽续费升级状态",
      );

      const renewed = await renewRelayLicense(relayHttpUrl, adminSecret, {
        room_slug: trialLicense.quota.room_slug,
        tier: "pro",
        add_days: 30,
        reset_used_bytes: true,
      });
      assert.equal(renewed.status, 200);
      assert.equal(renewed.data.quota.tier, "pro");

      await driver.call("ui/remote_configure", { activate_relay: true });
      const recovered = await pollUntil(
        "desktop reconnects after webhook renewal",
        async () => {
          const s = await driver.call("ui/snapshot");
          return s.remote_control?.relay_state === "Connected" &&
            s.remote_control?.relay_needs_billing === false
            ? s.remote_control
            : null;
        },
      );
      return {
        cutoffState: desktopQuotaSnap.relay_state,
        recoveredTier: recovered.relay_quota?.tier,
        recoveredQuotaBytes: recovered.relay_quota?.monthly_quota_bytes,
      };
    },
  );

  await recordCheck(
    "16-e2ee-rotation-and-revocation",
    "桌面端 E2EE 256-bit 主密钥一键轮换与已配对移动设备令牌吊销",
    async () => {
      const before = (await driver.call("ui/snapshot")).remote_control;
      assert.ok(before.paired_devices.length >= 1);

      const rotated = await driver.call("ui/remote_configure", {
        rotate_e2ee_key: true,
      });
      assert.ok(rotated.relay_e2ee_fingerprint);
      assert.notEqual(
        rotated.relay_e2ee_fingerprint,
        before.relay_e2ee_fingerprint,
      );

      for (const dev of rotated.paired_devices) {
        await driver.call("ui/remote_configure", {
          revoke_device_id: dev.device_id,
        });
      }
      const afterRevoke = (await driver.call("ui/snapshot")).remote_control;
      assert.equal(afterRevoke.paired_devices.length, 0);

      return {
        oldFingerprint: before.relay_e2ee_fingerprint,
        newFingerprint: rotated.relay_e2ee_fingerprint,
        remainingDevices: afterRevoke.paired_devices.length,
      };
    },
  );
}
