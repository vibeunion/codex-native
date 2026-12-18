// Desktop GPUI RPC feature verification steps (01-09) for codex-native E2E tour.
// Supports both offline deterministic mock mode and live OpenAI-compatible LLM mode (e.g. SenseNova).

import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fetchRelayHealth, issueRelayLicense } from "./relay-admin.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export async function pollUntil(
  label,
  fn,
  { timeoutMs = 25000, intervalMs = 160 } = {},
) {
  const deadline = Date.now() + timeoutMs;
  let lastErr = null;
  while (Date.now() < deadline) {
    try {
      const val = await fn();
      if (val) return val;
    } catch (err) {
      lastErr = err;
    }
    await sleep(intervalMs);
  }
  throw new Error(
    `Timed out waiting for [${label}] after ${timeoutMs}ms${lastErr ? `: ${lastErr.message}` : ""}`,
  );
}

export async function runDesktopFeatureChecks({
  driver,
  sb,
  relayHttpUrl,
  gatewayPort,
  adminSecret,
  liveCfg,
  recordCheck,
  captureDesktopShot,
}) {
  let proLicense = null;
  let trialLicense = null;
  let relayPairingUrl = "";
  const llmTimeoutMs = liveCfg.enabled ? 75000 : 25000;

  await recordCheck(
    "01-relayd-billing",
    "启动 cnx-relayd 零信任盲中继并签发 Pro / Trial 双档 cnxp_ 激活码",
    async () => {
      const health = await pollUntil("cnx-relayd health", async () => {
        const d = await fetchRelayHealth(relayHttpUrl);
        return d?.status === "ok" ? d : null;
      });
      assert.equal(health.mode, "zero-knowledge-e2ee");

      const proIssued = await issueRelayLicense(relayHttpUrl, adminSecret, {
        tier: "pro",
        duration_days: 30,
        external_ref: "e2e_pro_001",
      });
      assert.equal(proIssued.status, 201);
      proLicense = proIssued.data;
      assert.ok(proLicense.license_key.startsWith("cnxp_"));

      const trialIssued = await issueRelayLicense(relayHttpUrl, adminSecret, {
        tier: "trial",
        duration_days: 7,
        monthly_quota_bytes: 65536,
        max_frame_bytes: 24576,
        external_ref: "e2e_trial_002",
      });
      assert.equal(trialIssued.status, 201);
      trialLicense = trialIssued.data;
      assert.ok(trialLicense.license_key.startsWith("cnxp_"));

      return {
        relayUrl: relayHttpUrl,
        proRoom: proLicense.quota.room_slug,
        trialRoom: trialLicense.quota.room_slug,
        proQuotaBytes: proLicense.quota.monthly_quota_bytes,
        trialMaxFrameBytes: trialLicense.quota.max_frame_bytes,
      };
    },
  );

  await recordCheck(
    "02-desktop-boot",
    liveCfg.enabled
      ? "连通 codex-native 桌面设置表单：校验 /v1/chat/completions 与 /v1 双输入归一化、渠道去重及 /models 实时拉取"
      : "连通隔离态 codex-native 桌面窗口 CNX_UI_TEST_SOCK 并初始化离线配置",
    async () => {
      const ping = await driver.waitForReady(30000);
      assert.equal(ping.ok, true);

      if (!liveCfg.enabled) {
        const cfg = await driver.call("ui/configure_provider", {
          language: "zh",
          use_builtin_mock: true,
          model: "cnx-e2e-gpt-5.4",
          policy_profile: "codex_strict",
          trust_workspace: true,
          voice_cli_path: sb.mockWhisperPath,
          voice_model_path: sb.dummyModelPath,
          voice_language: "zh",
        });
        assert.equal(cfg.ok, true);
        assert.equal(cfg.voice_transcribe_ready, true);
        assert.ok(cfg.api_base.endsWith("/v1"));

        return {
          mode: "builtin-mock",
          desktopPid: ping.pid,
          version: ping.version,
          mockApiBase: cfg.api_base,
          policyProfile: cfg.policy_profile,
        };
      }

      // 1) Simulate user pasting full `/v1/chat/completions` URL into the Desktop Settings Channel Form.
      const cfgAlt = await driver.call("ui/configure_provider", {
        language: "zh",
        clear_registry: true,
        use_channel_form: true,
        channel_name: liveCfg.channelName,
        api_base: liveCfg.altApiBase,
        api_secret: liveCfg.secret,
        channel_models: liveCfg.model,
        fetch_channel_models: true,
        policy_profile: "codex_strict",
        trust_workspace: true,
        voice_cli_path: sb.mockWhisperPath,
        voice_model_path: sb.dummyModelPath,
        voice_language: "zh",
      });
      assert.equal(
        cfgAlt.ok,
        true,
        `Channel save error: ${cfgAlt.settings_error}`,
      );
      assert.equal(cfgAlt.voice_transcribe_ready, true);
      assert.equal(
        cfgAlt.api_base,
        liveCfg.apiBase,
        "Desktop channel form must normalize /v1/chat/completions to /v1",
      );

      const fetchedSnap = await pollUntil(
        "desktop live /models fetch completion",
        async () => {
          const s = await driver.call("ui/snapshot");
          if (s.settings_error) {
            throw new Error(`Settings error during /models: ${s.settings_error}`);
          }
          const reg = s.provider_registry;
          if (reg?.channel_fetching_id) return null;
          return (reg?.models?.length || 0) >= 2 ? s : null;
        },
        { timeoutMs: 30000 },
      );

      const fetchedModels = fetchedSnap.provider_registry.models.map(
        (m) => m.model_id,
      );
      assert.ok(
        fetchedModels.includes(liveCfg.model),
        `Fetched models [${fetchedModels.join(", ")}] should include ${liveCfg.model}`,
      );

      // 2) Re-submit Channel Form using `/v1` base URL and verify channel deduplication (still 1 channel).
      const cfgCanon = await driver.call("ui/configure_provider", {
        clear_registry: false,
        use_channel_form: true,
        channel_name: liveCfg.channelName,
        api_base: liveCfg.apiBase,
        api_secret: liveCfg.secret,
        channel_models: liveCfg.model,
        select_model_id: liveCfg.model,
      });
      assert.equal(cfgCanon.ok, true);
      assert.equal(
        cfgCanon.channels_count,
        1,
        "Saving both /v1/chat/completions and /v1 must deduplicate to a single channel",
      );

      const targetModelMeta = fetchedSnap.provider_registry.models.find(
        (m) => m.model_id === liveCfg.model,
      );

      return {
        mode: "live-llm",
        desktopPid: ping.pid,
        version: ping.version,
        inputAltUrl: liveCfg.altApiBase,
        normalizedBaseUrl: cfgAlt.api_base,
        channelsCountAfterBothInputs: cfgCanon.channels_count,
        activeModel: cfgCanon.model,
        fetchedModels,
        detectedVisionOnActiveModel: targetModelMeta?.detected_vision ?? null,
        policyProfile: cfgAlt.policy_profile,
      };
    },
  );

  if (liveCfg.enabled) {
    await recordCheck(
      "02b-raw-completions-url-direct-turn",
      "桌面端直传原始 /v1/chat/completions 端点 URL 发起真实大模型流式问答并切回渠道管理态",
      async () => {
        // Test raw un-normalized `/v1/chat/completions` directly on ModelConfig.api_base (simulating legacy/env input)
        const rawCfg = await driver.call("ui/configure_provider", {
          clear_registry: true,
          use_channel_form: false,
          api_base: liveCfg.altApiBase,
          api_secret: liveCfg.secret,
          model: liveCfg.model,
        });
        assert.equal(rawCfg.api_base, liveCfg.altApiBase);

        await driver.call("ui/chat_submit", {
          prompt: "请直接计算 19 + 23 等于多少，回答中包含数字 42 即可（不要调用任何工具）。",
        });
        const rawSnap = await pollUntil(
          "raw /v1/chat/completions live turn finish",
          async () => {
            const s = await driver.call("ui/snapshot");
            if (s.any_executing) return null;
            if (s.run_error) {
              throw new Error(`Live LLM turn failed: ${s.run_error}`);
            }
            const msgs = s.active_session?.messages || [];
            return msgs.some(
              (m) =>
                m.role === "assistant" && String(m.content || "").includes("42"),
            )
              ? s
              : null;
          },
          { timeoutMs: llmTimeoutMs },
        );

        // Restore Channel Form + fetched catalog for subsequent workbench & mobile PWA tests
        await driver.call("ui/configure_provider", {
          clear_registry: true,
          use_channel_form: true,
          channel_name: liveCfg.channelName,
          api_base: liveCfg.altApiBase,
          api_secret: liveCfg.secret,
          channel_models: liveCfg.model,
          fetch_channel_models: true,
          select_model_id: liveCfg.model,
        });
        await pollUntil(
          "channel catalog restored",
          async () => {
            const s = await driver.call("ui/snapshot");
            return !s.provider_registry?.channel_fetching_id &&
              (s.provider_registry?.models?.length || 0) >= 2
              ? s
              : null;
          },
          { timeoutMs: 30000 },
        );
        await driver.call("ui/configure_provider", {
          clear_registry: false,
          select_model_id: liveCfg.model,
        });
        await driver.call("ui/chat_new", {});

        const reply =
          rawSnap.active_session.messages.find((m) => m.role === "assistant")
            ?.content || "";
        return {
          rawApiBaseTested: liveCfg.altApiBase,
          replyPreview: String(reply).slice(0, 80),
        };
      },
    );
  }

  await recordCheck(
    "03-desktop-stream-chat",
    "桌面端工作台流式对话与会话消息落盘校验",
    async () => {
      const prompt = liveCfg.enabled
        ? "请用中文简短回答：Rust 标准库中 Option<T> 枚举的两个变体分别叫什么？（请包含 Some 和 None，不要调用任何工具）"
        : "请检查隔离靶场工作区架构并流式汇报状态";
      await driver.call("ui/chat_submit", { prompt });
      const snap = await pollUntil(
        "desktop stream turn finish",
        async () => {
          const s = await driver.call("ui/snapshot");
          if (s.any_executing) return null;
          if (s.run_error) {
            throw new Error(`Desktop stream turn error: ${s.run_error}`);
          }
          const msgs = s.active_session?.messages || [];
          return msgs.some((m) => {
            if (m.role !== "assistant") return false;
            const txt = String(m.content || "");
            return liveCfg.enabled
              ? txt.includes("Some") && txt.includes("None")
              : txt.includes("流式响应验证通过");
          })
            ? s
            : null;
        },
        { timeoutMs: llmTimeoutMs },
      );
      await captureDesktopShot(
        driver,
        "01-desktop-streaming-chat",
        "桌面工作台流式对话完成态",
      );
      const assistantMsg = snap.active_session.messages.find(
        (m) => m.role === "assistant",
      );
      return {
        sessionId: snap.active_session.id,
        messageCount: snap.active_session.message_count,
        replyPreview: String(assistantMsg?.content || "").slice(0, 90),
      };
    },
  );

  await recordCheck(
    "03b-desktop-stream-perf-isolation",
    "流式输出期间 GPUI 子视图零无关重绘、增量前缀缓存命中与 P95 帧耗时回归门禁",
    async () => {
      // Mount the right-hand files panel before resetting telemetry so any spurious
      // cross-domain broadcast during streaming would wake ReviewPaneView.
      await driver.call("ui/navigate", {
        nav: "chat",
        right_panel_tab: "files",
        right_panel_visible: true,
      });
      await sleep(80);

      const resetBefore = await driver.call("ui/perf_reset", {});
      assert.equal(resetBefore.ok, true);

      const clearedSnap = await driver.call("ui/perf_snapshot", {});
      assert.equal(clearedSnap.total_frames_recorded, 0);
      assert.equal(clearedSnap.sub_views.review_pane.renders, 0);
      assert.equal(clearedSnap.sub_views.terminal_drawer.renders, 0);

      const perfPrompt = liveCfg.enabled
        ? "请输出两段简短的架构说明并在中间附带一段 4 行 Rust 示例代码块，结尾写上“性能校验完成”（不要调用任何工具）。"
        : "e2e-perf-stream 请执行多段代码围栏流式渲染与子视图重绘隔离门禁校验";
      await driver.call("ui/chat_submit", { prompt: perfPrompt });

      await pollUntil(
        "desktop perf-isolation stream turn finish",
        async () => {
          const s = await driver.call("ui/snapshot");
          if (s.any_executing) return null;
          if (s.run_error) {
            throw new Error(`Perf stream turn error: ${s.run_error}`);
          }
          const msgs = s.active_session?.messages || [];
          const lastAssistant = [...msgs]
            .reverse()
            .find((m) => m.role === "assistant");
          if (!lastAssistant) return null;
          const txt = String(lastAssistant.content || "");
          return liveCfg.enabled
            ? txt.includes("性能校验完成") || txt.length >= 40
            : txt.includes("增量前缀缓存与子视图零无关重绘校验完成");
        },
        { timeoutMs: llmTimeoutMs },
      );

      // Give GPUI foreground executor one frame tick to flush final TranscriptView paint.
      await sleep(50);
      const perf = await driver.call("ui/perf_snapshot", {});
      const maxP95RenderUs = Number(
        process.env.CNX_E2E_MAX_P95_RENDER_US || "25000",
      );

      assert.ok(
        perf.sub_views.transcript.wakes >= 2,
        `Expected TranscriptView wakes >= 2 during streaming, got ${perf.sub_views.transcript.wakes}`,
      );
      assert.equal(
        perf.sub_views.review_pane.renders,
        0,
        `ReviewPaneView must have 0 unrelated re-renders during pure streaming turn (got ${perf.sub_views.review_pane.renders})`,
      );
      assert.equal(
        perf.sub_views.terminal_drawer.renders,
        0,
        `TerminalDrawerView must have 0 unrelated re-renders during pure streaming turn (got ${perf.sub_views.terminal_drawer.renders})`,
      );
      assert.ok(
        perf.sub_views.review_pane.skipped_by_epoch_gate >= 2,
        `Expected ReviewPaneView domain-epoch gate skips >= 2, got ${perf.sub_views.review_pane.skipped_by_epoch_gate}`,
      );
      assert.ok(
        perf.p95_render_us <= maxP95RenderUs,
        `P95 view build latency ${perf.p95_render_us} us exceeded budget ${maxP95RenderUs} us`,
      );
      if (!liveCfg.enabled && perf.sub_views.transcript.renders >= 2) {
        assert.ok(
          perf.prefix_cache.incremental_prefix_hits >= 1 ||
            perf.prefix_cache.last_frozen_prefix_bytes >= 96,
          `Expected incremental Markdown prefix cache activity, got ${JSON.stringify(perf.prefix_cache)}`,
        );
      }

      await driver.call("ui/navigate", {
        nav: "chat",
        right_panel_visible: false,
      });

      return {
        totalFrames: perf.total_frames_recorded,
        p50RenderUs: perf.p50_render_us,
        p95RenderUs: perf.p95_render_us,
        p99RenderUs: perf.p99_render_us,
        maxP95BudgetUs: maxP95RenderUs,
        transcriptRenders: perf.sub_views.transcript.renders,
        reviewPaneRenders: perf.sub_views.review_pane.renders,
        reviewPaneSkipped: perf.sub_views.review_pane.skipped_by_epoch_gate,
        terminalRenders: perf.sub_views.terminal_drawer.renders,
        prefixCacheHitRatePct: Number(
          (perf.prefix_cache.hit_rate_pct || 0).toFixed(1),
        ),
        frozenPrefixBytes: perf.prefix_cache.last_frozen_prefix_bytes,
      };
    },
  );

  await recordCheck(
    "04-desktop-tool-approval",
    "桌面端 CodexStrict 写入工具拦截弹窗与批准执行闭环",
    async () => {
      const prompt = liveCfg.enabled
        ? "请立即调用 write_file 工具在当前工作区创建文件 notes/desktop_approved.md，content 参数填入 SenseNova-Desktop-Approved（不要调用其他工具）。"
        : "请创建桌面端巡检记录 e2e-write:notes/desktop_approved.md";
      await driver.call("ui/chat_submit", { prompt });
      const pendingSnap = await pollUntil(
        "desktop pending write approval",
        async () => {
          const s = await driver.call("ui/snapshot");
          if (!s.any_executing && s.run_error) {
            throw new Error(`Turn failed before tool call: ${s.run_error}`);
          }
          return (s.pending_approvals?.length || 0) >= 1 ? s : null;
        },
        { timeoutMs: llmTimeoutMs },
      );
      assert.equal(pendingSnap.pending_approvals[0].tool_name, "write_file");
      await captureDesktopShot(
        driver,
        "02-desktop-tool-approval",
        "桌面端写入工具审批拦截卡片",
      );

      await driver.call("ui/chat_approve", { decision: "allow_once" });
      await pollUntil(
        "desktop write tool completion",
        async () => {
          const s = await driver.call("ui/snapshot");
          if (s.pending_approvals?.length > 0) {
            await driver.call("ui/chat_approve", { decision: "allow_once" });
            return null;
          }
          if (s.any_executing) return null;
          if (s.run_error) {
            throw new Error(`Post-approval turn error: ${s.run_error}`);
          }
          const msgs = s.active_session?.messages || [];
          const hasToolResult = msgs.some((m) => m.role === "tool");
          const lastAssistant = [...msgs]
            .reverse()
            .find((m) => m.role === "assistant");
          if (liveCfg.enabled) {
            return hasToolResult &&
              lastAssistant &&
              String(lastAssistant.content || "").trim().length > 0
              ? s
              : null;
          }
          return msgs.some(
            (m) =>
              m.role === "assistant" &&
              String(m.content || "").includes("工具执行已完成"),
          )
            ? s
            : null;
        },
        { timeoutMs: llmTimeoutMs },
      );

      const writtenFile = path.join(sb.wsDir, "notes", "desktop_approved.md");
      assert.ok(fs.existsSync(writtenFile), "Approved file must exist on disk");
      const diskText = fs.readFileSync(writtenFile, "utf8");
      if (liveCfg.enabled) {
        assert.ok(diskText.includes("SenseNova-Desktop-Approved"));
      }
      return {
        approvedFile: "notes/desktop_approved.md",
        bytesWritten: Buffer.byteLength(diskText),
      };
    },
  );

  await recordCheck(
    "05-desktop-fork",
    "桌面端会话分支 Fork 克隆与独立会话树校验",
    async () => {
      const before = await driver.call("ui/snapshot");
      const forked = await driver.call("ui/chat_fork", {});
      assert.equal(forked.ok, true);
      assert.notEqual(forked.session_id, before.active_session.id);
      assert.ok(forked.conversations_count >= 2);
      return {
        parentSessionId: before.active_session.id,
        forkedSessionId: forked.session_id,
        conversationsCount: forked.conversations_count,
      };
    },
  );

  await recordCheck(
    "06-desktop-xlsx-preview",
    "右侧文件面板多工作表 .xlsx 表格解析与 Sheet 动态切换校验",
    async () => {
      await driver.call("ui/navigate", {
        right_panel_tab: "files",
        right_panel_visible: true,
      });
      await driver.call("ui/file_preview", { path: "reports/metrics.xlsx" });

      const sheet1Snap = await pollUntil("xlsx sheet 1 loaded", async () => {
        const s = await driver.call("ui/snapshot");
        return s.file_preview?.tabular?.active_sheet === "Overview" ? s : null;
      });
      assert.deepEqual(sheet1Snap.file_preview.tabular.sheets, [
        "Overview",
        "RelayLedger",
      ]);
      assert.deepEqual(sheet1Snap.file_preview.tabular.headers, [
        "Module",
        "LatencyMs",
        "Healthy",
      ]);

      await driver.call("ui/file_preview", { xlsx_sheet: "RelayLedger" });
      const sheet2Snap = await pollUntil("xlsx sheet 2 switched", async () => {
        const s = await driver.call("ui/snapshot");
        return s.file_preview?.tabular?.active_sheet === "RelayLedger"
          ? s
          : null;
      });
      assert.deepEqual(sheet2Snap.file_preview.tabular.headers, [
        "Tier",
        "QuotaMiB",
        "Cipher",
      ]);
      assert.ok(
        JSON.stringify(sheet2Snap.file_preview.tabular.first_row).includes(
          "AES-256-GCM",
        ),
      );
      await captureDesktopShot(
        driver,
        "03-desktop-xlsx-multisheet",
        "右侧面板多工作表 XLSX (RelayLedger Sheet) 预览",
      );
      return {
        sheets: sheet2Snap.file_preview.tabular.sheets,
        activeSheet: sheet2Snap.file_preview.tabular.active_sheet,
      };
    },
  );

  await recordCheck(
    "07-desktop-git-diff",
    "右侧 Git Diff 审查面板工作区变更检测校验",
    async () => {
      await driver.call("ui/navigate", {
        right_panel_tab: "diff",
        right_panel_visible: true,
      });
      const diffSnap = await pollUntil("desktop git diff files", async () => {
        const s = await driver.call("ui/snapshot");
        return (s.review?.files?.length || 0) > 0 ? s : null;
      });
      await captureDesktopShot(
        driver,
        "04-desktop-git-diff",
        "桌面端右侧 Git Diff 审查面板",
      );
      return { changedFilesCount: diffSnap.review.files.length };
    },
  );

  await recordCheck(
    "08-desktop-automations-doctor",
    "定时自动化任务创建 (Worktree 模式) 与 /doctor 环境自检校验",
    async () => {
      const autoRes = await driver.call("ui/automation_create", {
        name: "每日盲中继与工作区健康巡检",
        prompt: "运行 cargo check 并核验盲中继配额余量",
        schedule_kind: "daily",
        minutes: 60,
        use_worktree: true,
      });
      assert.equal(autoRes.ok, true);
      assert.equal(autoRes.count, 1);
      await captureDesktopShot(
        driver,
        "05-desktop-automations",
        "桌面端定时自动化任务面板",
      );

      await driver.call("ui/navigate", {
        nav: "chat",
        right_panel_visible: false,
      });
      await driver.call("ui/doctor_run", { post_to_chat: true });
      const docSnap = await pollUntil("/doctor report populated", async () => {
        const s = await driver.call("ui/snapshot");
        return (s.doctor?.checks_count || 0) >= 5 ? s : null;
      });
      return {
        automationId: autoRes.latest_id,
        doctorChecks: docSnap.doctor.checks_count,
        doctorOkCount: docSnap.doctor.ok_count,
      };
    },
  );

  await recordCheck(
    "09-desktop-remote-4tab-qr",
    "设置页远程控制四通道二维码一键切换与 Pro 盲中继 cnxp_ 握手校验",
    async () => {
      await driver.call("ui/navigate", {
        settings_section: "agent-config",
        show_settings: true,
      });
      await driver.call("ui/remote_configure", {
        bind_port: gatewayPort,
        allow_lan_or_tailscale: true,
        advertise_host: "100.101.102.103:9443",
        relay_endpoint: relayHttpUrl,
        relay_upgrade_url: `${relayHttpUrl}/upgrade`,
        relay_license_key: proLicense.license_key,
        enabled: true,
        activate_relay: true,
        rescan_nics: true,
      });

      const connected = await pollUntil("Pro relay Connected", async () => {
        const s = await driver.call("ui/snapshot");
        return s.remote_control?.relay_state === "Connected"
          ? s.remote_control
          : null;
      });
      assert.equal(connected.relay_needs_billing, false);
      assert.ok(connected.relay_e2ee_fingerprint);

      const lanCfg = await driver.call("ui/remote_configure", {
        qr_channel: "lan",
      });
      assert.equal(lanCfg.qr_channel, "Lan");
      assert.ok(lanCfg.active_pairing_url.includes("#mode=direct&pair="));
      assert.ok(lanCfg.qr_matrix_size >= 21);

      const tsCfg = await driver.call("ui/remote_configure", {
        qr_channel: "tailscale",
      });
      assert.equal(tsCfg.qr_channel, "Tailscale");

      const customCfg = await driver.call("ui/remote_configure", {
        qr_channel: "custom",
      });
      assert.equal(customCfg.qr_channel, "Custom");
      assert.ok(customCfg.active_pairing_url.includes("#mode=direct&pair="));

      const proCfg = await driver.call("ui/remote_configure", {
        qr_channel: "relay_pro",
      });
      assert.equal(proCfg.qr_channel, "RelayPro");
      assert.ok(
        proCfg.active_pairing_url.startsWith(
          `${relayHttpUrl}/#room=${proLicense.quota.room_slug}&k=`,
        ),
      );
      assert.ok(proCfg.active_pairing_url.includes("&pair="));
      assert.ok(proCfg.qr_matrix_size >= 29);
      relayPairingUrl = proCfg.active_pairing_url;

      await captureDesktopShot(
        driver,
        "06-desktop-remote-qr-relay",
        "桌面端设置页 Pro 云中继在线态与配对二维码",
      );

      return {
        lanIpv4Count: proCfg.lan_ipv4s?.length || 0,
        tailscaleIpv4Count: proCfg.tailscale_ipv4s?.length || 0,
        e2eeFingerprint: connected.relay_e2ee_fingerprint,
        qrMatrixSize: proCfg.qr_matrix_size,
      };
    },
  );

  return { proLicense, trialLicense, relayPairingUrl };
}
