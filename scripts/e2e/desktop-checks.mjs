// Desktop GPUI RPC feature verification steps for codex-native E2E tour.
// Supports both offline deterministic mock mode and live LLM gateway mode (e.g. SenseNova).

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

  await recordCheck(
    "02a-desktop-onboarding-and-progressive-settings",
    "桌面端 30 秒首屏引导卡片、一键填入示例任务与设置页精简/专家视图渐进披露校验",
    async () => {
      const initialSnap = await driver.call("ui/snapshot");
      assert.equal(
        initialSnap.onboarding?.completed,
        false,
        "Fresh isolated sandbox must start with onboarding_completed === false",
      );
      assert.equal(
        initialSnap.onboarding?.wizard_visible,
        true,
        "Empty stage must surface the 30-second quick-start onboarding card on first run",
      );
      assert.equal(
        initialSnap.onboarding?.settings_expert_mode,
        false,
        "Settings must default to Essential progressive disclosure mode",
      );

      const expectedZcodeSections = [
        "general",
        "appearance",
        "providers",
        "shortcuts",
        "agent-capabilities",
        "skills",
        "subagents",
        "activity",
        "agentconfig",
      ];
      await driver.call("ui/navigate", {
        settings_section: "general",
        show_settings: true,
      });
      const essentialSnap = await driver.call("ui/snapshot");
      assert.deepEqual(
        essentialSnap.onboarding.visible_settings_sections,
        expectedZcodeSections,
        "ZCode-aligned settings rail must expose all 9 primary sections directly",
      );

      const searchInEssential = await driver.call("ui/onboarding", {
        settings_search_query: "subagent",
      });
      assert.equal(searchInEssential.onboarding.settings_expert_mode, false);
      assert.ok(
        searchInEssential.onboarding.settings_search_hits_count >= 1,
        "Settings Search must preserve 100% reachability across all sections",
      );

      const expertSnap = await driver.call("ui/onboarding", {
        settings_search_query: "",
        settings_expert_mode: true,
      });
      assert.equal(expertSnap.onboarding.settings_expert_mode, true);
      assert.deepEqual(
        expertSnap.onboarding.visible_settings_sections,
        expectedZcodeSections,
      );

      await driver.call("ui/onboarding", {
        settings_expert_mode: false,
      });
      await driver.call("ui/navigate", {
        nav: "chat",
        show_settings: false,
      });

      const starterRes = await driver.call("ui/onboarding", {
        action: "try_starter_task",
      });
      assert.equal(starterRes.onboarding.completed, true);
      assert.equal(starterRes.onboarding.wizard_visible, false);
      assert.ok(
        String(starterRes.composer_draft || "").includes("工作区"),
        `Starter task action must prefill composer draft, got: ${starterRes.composer_draft}`,
      );

      const cleared = await driver.call("ui/onboarding", {
        action: "clear_draft",
      });
      assert.equal(cleared.composer_draft, "");

      return {
        essentialSectionCount:
          essentialSnap.onboarding.visible_settings_sections.length,
        expertSectionCount:
          expertSnap.onboarding.visible_settings_sections.length,
        searchHitsInEssentialMode:
          searchInEssential.onboarding.settings_search_hits_count,
        starterDraftPrefilled: true,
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
    "05b-desktop-inline-span-annotations",
    "主会话段落与代码块 ① ② ③ 多点编号批注、删除重排与 <inline_annotations> 自动注入校验",
    async () => {
      const q1 = await driver.call("ui/annotation", {
        action: "queue",
        kind: "paragraph",
        anchor_key: "e2e-msg:p:0:0:0",
        target_title: "Paragraph #1",
        excerpt: "增量前缀缓存与子视图零无关重绘校验完成",
        comment: "补充 P99 帧预算阈值说明",
      });
      assert.equal(q1.count, 1);
      assert.equal(q1.items[0].badge, "①");

      const q2 = await driver.call("ui/annotation", {
        action: "queue",
        kind: "code",
        anchor_key: "e2e-msg:code:0:1",
        target_title: "src/lib.rs",
        excerpt: "pub fn verify_frame_isolation(renders: u64) -> bool",
        comment: "将该断言函数改为 const fn",
      });
      assert.equal(q2.count, 2);
      assert.equal(q2.items[1].badge, "②");

      const q3 = await driver.call("ui/annotation", {
        action: "queue",
        kind: "reasoning",
        anchor_key: "e2e-msg:reason:0:2",
        target_title: "Reasoning #1",
        excerpt: "核对子视图重绘域掩码路由",
        comment: "确认终端抽屉域掩码保持隔离",
      });
      assert.equal(q3.count, 3);
      assert.equal(q3.items[2].badge, "③");

      // Remove annotation #2 and verify remaining items renumber cleanly to ① and ②.
      const afterRemove = await driver.call("ui/annotation", {
        action: "remove",
        number: 2,
      });
      assert.equal(afterRemove.count, 2);
      assert.equal(afterRemove.items[0].badge, "①");
      assert.equal(afterRemove.items[1].badge, "②");
      assert.equal(
        afterRemove.items[1].comment,
        "确认终端抽屉域掩码保持隔离",
      );
      assert.ok(
        String(afterRemove.prompt_appendix_preview || "").includes(
          "<inline_annotations>",
        ),
      );

      const beforeTurnSnap = await driver.call("ui/snapshot");
      const prevMsgCount = beforeTurnSnap.active_session.message_count;
      const submitPrompt = liveCfg.enabled
        ? "请确认收到上述编号批注，仅用一句话回复“编号批注已全部处理”（不要调用任何工具）。"
        : "请按编号批注逐条响应修订要求";
      await driver.call("ui/chat_submit", { prompt: submitPrompt });

      const finishedSnap = await pollUntil(
        "inline span annotations turn finish",
        async () => {
          const s = await driver.call("ui/snapshot");
          if (s.any_executing) return null;
          if (s.run_error) {
            throw new Error(`Annotation turn failed: ${s.run_error}`);
          }
          return (s.active_session?.message_count || 0) >= prevMsgCount + 2
            ? s
            : null;
        },
        { timeoutMs: llmTimeoutMs },
      );

      assert.equal(
        finishedSnap.inline_annotations.count,
        0,
        "Composer annotation tray must drain to 0 once submitted",
      );
      const userMsgs = finishedSnap.active_session.messages.filter(
        (m) => m.role === "user",
      );
      const latestUserContent = String(
        userMsgs[userMsgs.length - 1]?.content || "",
      );
      assert.ok(
        latestUserContent.includes("<inline_annotations>") &&
          latestUserContent.includes("</inline_annotations>"),
        `Submitted user prompt must inject <inline_annotations> block, got: ${latestUserContent}`,
      );
      assert.ok(
        latestUserContent.includes("①") &&
          latestUserContent.includes("②") &&
          latestUserContent.includes("补充 P99 帧预算阈值说明") &&
          latestUserContent.includes("确认终端抽屉域掩码保持隔离"),
        "Injected <inline_annotations> block must preserve renumbered ①/② badges and comments",
      );

      return {
        queuedPeakCount: 3,
        injectedCountAfterRemove: 2,
        trayDrainedToZero: finishedSnap.inline_annotations.count === 0,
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
    "08b-desktop-zero-git-scratchpad",
    "零 Git 临时草稿箱一键初始化、无仓库状态校验、一键升级 Git 项目与切回主工作区闭环",
    async () => {
      const mainWsReal = fs.realpathSync(sb.wsDir);
      const openRes = await driver.call("ui/scratchpad", { action: "open" });
      assert.equal(openRes.ok, true);

      const scratchSnap = await pollUntil(
        "desktop switched to zero-Git scratchpad workspace",
        async () => {
          const s = await driver.call("ui/snapshot");
          return s.is_scratchpad_workspace === true ? s : null;
        },
      );
      const scratchDir = scratchSnap.workspace_dir;
      assert.equal(
        scratchSnap.workspace_has_git,
        false,
        "Fresh scratchpad workspace must not require or contain a .git directory",
      );
      assert.ok(
        fs.existsSync(path.join(scratchDir, "README.md")),
        "Scratchpad workspace must auto-initialize README.md",
      );
      assert.equal(fs.existsSync(path.join(scratchDir, ".git")), false);

      fs.writeFileSync(
        path.join(scratchDir, "prototype.rs"),
        "pub fn quick_experiment() -> usize { 42 }\n",
        "utf8",
      );

      const promoted = await driver.call("ui/scratchpad", {
        action: "promote_to_git",
      });
      assert.equal(
        promoted.ok,
        true,
        `Scratchpad Git promotion failed: ${promoted.status_message}`,
      );
      assert.equal(promoted.workspace_has_git, true);
      assert.ok(
        fs.existsSync(path.join(scratchDir, ".git")),
        "Promoted scratchpad must initialize .git repository",
      );
      assert.ok(
        fs.existsSync(path.join(scratchDir, ".gitignore")),
        "Promoted scratchpad must generate protective .gitignore",
      );

      // Switch back to the primary isolated test workspace so downstream remote/mobile checks stay anchored.
      await driver.call("ui/scratchpad", {
        action: "switch_workspace",
        path: sb.wsDir,
      });
      await pollUntil("desktop switched back to primary workspace", async () => {
        const s = await driver.call("ui/snapshot");
        if (!s.workspace_dir || !fs.existsSync(s.workspace_dir)) return null;
        return fs.realpathSync(s.workspace_dir) === mainWsReal ? s : null;
      });

      return {
        scratchpadDir: scratchDir,
        promotedToGit: promoted.workspace_has_git,
        restoredWorkspace: sb.wsDir,
      };
    },
  );

  await recordCheck(
    "08c-desktop-dlp-turn-selective-share-bundle",
    "按回合筛选会话分享包、DLP 敏感凭证自动脱敏、只读拦截与剪贴板复刻续聊闭环",
    async () => {
      const freshThread = await driver.call("ui/chat_new", {});
      assert.equal(freshThread.ok, true);
      const sourceSessionId = freshThread.session_id;
      const syntheticSecretRaw = "E2ESecretTokenValue9876543210ABCDEF";
      const syntheticToken = `sk-proj-${syntheticSecretRaw}`;

      const turn0Prompt = liveCfg.enabled
        ? `第一轮配置巡检：请勿重复本句中的凭证串 ${syntheticToken}，直接回复“第一轮巡检记录完成”（不要调用任何工具）。`
        : `第一轮配置巡检样本 ${syntheticToken}`;
      await driver.call("ui/chat_submit", { prompt: turn0Prompt });
      await pollUntil(
        "share bundle turn 0 finished",
        async () => {
          const s = await driver.call("ui/snapshot");
          if (s.any_executing) return null;
          if (s.run_error) throw new Error(`Share turn 0 error: ${s.run_error}`);
          return (s.active_session?.messages || []).filter(
            (m) => m.role === "assistant",
          ).length >= 1
            ? s
            : null;
        },
        { timeoutMs: llmTimeoutMs },
      );

      const turn1Marker = "第二轮公开基准核验标记";
      const turn1Prompt = liveCfg.enabled
        ? `${turn1Marker}：请直接回复“第二轮记录完成”（不要调用任何工具）。`
        : `${turn1Marker}：归档公开健康检查结论`;
      await driver.call("ui/chat_submit", { prompt: turn1Prompt });
      await pollUntil(
        "share bundle turn 1 finished",
        async () => {
          const s = await driver.call("ui/snapshot");
          if (s.any_executing) return null;
          if (s.run_error) throw new Error(`Share turn 1 error: ${s.run_error}`);
          return (s.active_session?.messages || []).filter(
            (m) => m.role === "assistant",
          ).length >= 2
            ? s
            : null;
        },
        { timeoutMs: llmTimeoutMs },
      );

      // Select only Turn 0 (omitting Turn 1) and export as View-Only with 7-day TTL.
      const selRes = await driver.call("ui/share_bundle", {
        action: "select_turns",
        turns: [0],
      });
      assert.deepEqual(selRes.selected_turns, [0]);

      const roExport = await driver.call("ui/share_bundle", {
        action: "export",
        access_mode: "view_only",
        ttl_hours: 168,
      });
      assert.equal(roExport.ok, true);
      assert.ok(fs.existsSync(roExport.bundle_json_path));
      assert.ok(fs.existsSync(roExport.standalone_html_path));

      const roJsonRaw = fs.readFileSync(roExport.bundle_json_path, "utf8");
      const roHtmlRaw = fs.readFileSync(roExport.standalone_html_path, "utf8");
      const roBundle = JSON.parse(roJsonRaw);
      assert.equal(roBundle.access_mode, "view_only");
      assert.ok(
        Number(roBundle.expires_at) > Number(roBundle.created_at),
        "7-day TTL share bundle must populate expires_at > created_at",
      );
      assert.ok(
        roBundle.dlp_redactions_applied >= 1,
        `Expected DLP redaction count >= 1, got ${roBundle.dlp_redactions_applied}`,
      );
      assert.equal(
        roJsonRaw.includes(syntheticSecretRaw),
        false,
        "Exported share JSON must never contain raw secret token bytes",
      );
      assert.equal(
        roHtmlRaw.includes(syntheticSecretRaw),
        false,
        "Exported standalone share HTML must never contain raw secret token bytes",
      );
      assert.equal(
        roJsonRaw.includes(turn1Marker),
        false,
        "Turn-selective share [0] must exclude unselected Turn 1 messages",
      );

      // View-Only share bundle in clipboard must reject Fork & Continue import.
      const blockedImport = await driver.call("ui/share_bundle", {
        action: "import_clipboard",
      });
      assert.equal(
        blockedImport.imported,
        false,
        "View-Only share bundle must block Fork & Continue import",
      );
      assert.equal(blockedImport.active_session_id, sourceSessionId);

      // Export as ForkAndContinue and verify clipboard import creates a scrubbed forked session.
      const forkExport = await driver.call("ui/share_bundle", {
        action: "export",
        access_mode: "fork_and_continue",
        turns: [0],
      });
      assert.equal(forkExport.ok, true);

      const okImport = await driver.call("ui/share_bundle", {
        action: "import_clipboard",
      });
      assert.equal(
        okImport.imported,
        true,
        `Forkable share bundle import failed: ${okImport.status_message}`,
      );
      assert.notEqual(okImport.active_session_id, sourceSessionId);
      assert.ok(
        String(okImport.active_session_title || "").includes("(Forked)"),
        `Imported session title should carry (Forked) suffix, got ${okImport.active_session_title}`,
      );

      const importedSnap = await driver.call("ui/snapshot");
      const serializedMsgs = JSON.stringify(
        importedSnap.active_session.messages || [],
      );
      assert.equal(
        serializedMsgs.includes(syntheticSecretRaw),
        false,
        "Imported forked session messages must remain completely free of raw secrets",
      );
      assert.equal(
        serializedMsgs.includes(turn1Marker),
        false,
        "Imported forked session must contain only the selected Turn 0 messages",
      );

      return {
        dlpRedactionsApplied: roBundle.dlp_redactions_applied,
        viewOnlyImportBlocked: !blockedImport.imported,
        forkedSessionId: okImport.active_session_id,
        forkedSessionTitle: okImport.active_session_title,
      };
    },
  );

  await recordCheck(
    "08d-desktop-wave11-product-capabilities",
    "活体目标契约验收门禁、会话级沙箱隔离与自动化预检、子包作用域、CDP 源码反查及会话提炼技能闭环校验",
    async () => {
      // P1: Living Goal Contract + milestone toggle + verification failure auto-repair prompt
      const goalSet = await driver.call("ui/goal_contract", {
        action: "set",
        objective:
          " Harden auth session refresh | - [ ] Add token rotation | - [ ] Add retry spec | verify: cargo test | protect: Cargo.lock ",
      });
      assert.equal(goalSet.has_goal, true);
      assert.equal(goalSet.milestones_total, 2);
      assert.equal(goalSet.verification_command, "cargo test");
      assert.deepEqual(goalSet.protected_paths, ["Cargo.lock"]);

      const goalToggled = await driver.call("ui/goal_contract", {
        action: "toggle_milestone",
        index: 0,
      });
      assert.equal(goalToggled.milestones_done, 1);

      const goalFailed = await driver.call("ui/goal_contract", {
        action: "record_verify",
        passed: false,
        output: "assertion failed in refresh_token_rotates_cleanly",
      });
      assert.equal(goalFailed.verification_status, "Failed");
      assert.ok(
        String(goalFailed.auto_repair_prompt || "").includes(
          "refresh_token_rotates_cleanly",
        ),
      );

      // P2: Per-thread sandbox override without mutating global sandbox + automation preflight
      const sbBefore = await driver.call("ui/thread_sandbox", {});
      const globalBefore = sbBefore.global_sandbox_mode;
      const sbThread = await driver.call("ui/thread_sandbox", {
        sandbox_mode: "read_only",
        automation_prompt: "Fix lint issues and git push https://example.com/repo.git",
      });
      assert.equal(sbThread.session_sandbox_override, "read_only");
      assert.equal(sbThread.effective_sandbox_mode, "ReadOnly");
      assert.equal(sbThread.global_sandbox_mode, globalBefore);
      assert.equal(
        sbThread.automation_preflight?.recommended_mode,
        "WorkspaceWrite",
      );
      assert.equal(
        sbThread.automation_preflight?.recommended_allow_network,
        true,
      );
      await driver.call("ui/thread_sandbox", { sandbox_mode: "inherit" });

      // P3: Monorepo package scope selection
      const scopeRes = await driver.call("ui/package_scope", {
        scope: "packages/core",
      });
      assert.equal(scopeRes.active_scope, "packages/core");
      await driver.call("ui/package_scope", { scope: "" });

      // P4: Live CDP event frame ingestion
      const cdpRes = await driver.call("ui/cdp_inject", {
        raw_frame: JSON.stringify({
          method: "Runtime.exceptionThrown",
          params: {
            exceptionDetails: {
              text: "TypeError: cannot read property",
              url: "http://localhost:3000/app.js",
              lineNumber: 9,
            },
          },
        }),
      });
      assert.equal(cdpRes.ingested, true);

      // P5: Terminal non-zero exit banner & DLP triage prompt
      const ptyFail = await driver.call("ui/pty_triage", {
        action: "simulate_failure",
        exit_code: 101,
        command: "cargo test --workspace",
      });
      assert.equal(ptyFail.banner_active, true);
      assert.equal(ptyFail.exit_code, 101);
      assert.ok(String(ptyFail.triage_prompt || "").includes("cargo test --workspace"));
      const ptyDismiss = await driver.call("ui/pty_triage", { action: "dismiss" });
      assert.equal(ptyDismiss.banner_active, false);

      // P7: 1-Click Session-to-Skill crystallization + Cross-Project Triage Inbox query
      const skillRes = await driver.call("ui/skill_crystallize", {
        scope: "workspace",
        name: "e2e-verified-workflow",
      });
      assert.equal(skillRes.ok, true);
      assert.ok(String(skillRes.saved_path || "").endsWith("SKILL.md"));

      const triageRes = await driver.call("ui/triage_inbox", {});
      assert.ok(typeof triageRes.count === "number");

      return {
        goalMilestones: `${goalToggled.milestones_done}/${goalSet.milestones_total}`,
        threadSandboxIsolated: true,
        automationPreflightRecommended:
          sbThread.automation_preflight?.recommended_mode,
        crystallizedSkillPath: skillRes.saved_path,
        triageCount: triageRes.count,
      };
    },
  );


  await recordCheck(
    "08e-desktop-wave12-product-capabilities",
    "Wave 12 产品能力回归：配额暂停倒计时与自动续跑、低风险审批自动复核、双模式与独立回复语言、设计规范巡检、系统打开直挂与安全模式哨兵",
    async () => {
      await driver.call("ui/goal_contract", {
        action: "set",
        objective: "Migrate API module | protect: secrets/prod.env",
      });

      const quotaPaused = await driver.call("ui/quota_pause", {
        action: "trigger",
        error:
          "HTTP 429: usage_limit_reached: 5-hour rolling window exhausted. Try again in 2m 0s.",
        now_ms: 100000,
      });
      assert.equal(quotaPaused.paused, true);
      assert.equal(quotaPaused.goal_status, "paused_quota_limit");

      const quotaResumed = await driver.call("ui/quota_pause", {
        action: "tick_auto_resume",
        now_ms: 250000,
      });
      assert.equal(quotaResumed.resumed, true);
      assert.equal(quotaResumed.paused, false);
      assert.equal(quotaResumed.goal_status, "running");

      const revSet = await driver.call("ui/approvals_reviewer", {
        action: "set",
        mode: "auto_review",
      });
      assert.equal(revSet.effective, "auto_review");

      const revSafe = await driver.call("ui/approvals_reviewer", {
        action: "evaluate",
        tool: "bash",
        args: { command: "cargo test --lib" },
      });
      assert.equal(revSafe.auto_approved, true);

      const revProtected = await driver.call("ui/approvals_reviewer", {
        action: "evaluate",
        tool: "write_file",
        args: { path: "secrets/prod.env" },
      });
      assert.equal(revProtected.auto_approved, false);

      await driver.call("ui/approvals_reviewer", {
        action: "set",
        mode: "user",
      });

      const wbOffice = await driver.call("ui/workbench_mode", {
        mode: "office_research",
        reply_language: "english",
      });
      assert.equal(wbOffice.workbench_mode, "office_research");
      assert.equal(wbOffice.reply_language, "english");
      assert.equal(wbOffice.right_panel_tab, "files");
      assert.ok(wbOffice.reply_directive.includes("English"));

      await driver.call("ui/workbench_mode", {
        mode: "coding",
        reply_language: "follow_ui",
      });

      const uiSampleFile = path.join(workspaceDir, "Wave12SampleCard.tsx");
      fs.writeFileSync(
        uiSampleFile,
        '<div style="color: #999999; background-color: #ffffff; padding: 17px;"><img src="logo.png" /></div>\n',
        "utf8",
      );
      const designRes = await driver.call("ui/design_check", {
        action: "audit",
        files: ["Wave12SampleCard.tsx"],
      });
      assert.equal(designRes.files_scanned, 1);
      assert.ok(designRes.finding_count >= 3);
      await driver.call("ui/design_check", { action: "clear" });

      const attachRes = await driver.call("ui/open_with_attach", {
        path: uiSampleFile,
      });
      assert.equal(attachRes.attached_kind, "file");
      assert.ok(attachRes.draft_files.includes("Wave12SampleCard.tsx"));
      fs.rmSync(uiSampleFile, { force: true });

      const crashSim = await driver.call("ui/safe_mode_sentinel", {
        action: "simulate_crash_loop",
      });
      assert.equal(crashSim.sentinel.safe_mode_recommended, true);
      const safeActive = await driver.call("ui/safe_mode_sentinel", {
        action: "enter_safe_mode",
      });
      assert.equal(safeActive.sentinel.safe_mode_active, true);
      const safeAck = await driver.call("ui/safe_mode_sentinel", {
        action: "acknowledge",
      });
      assert.equal(safeAck.sentinel.safe_mode_active, false);

      return {
        quotaAutoResumed: quotaResumed.resumed,
        reviewerSafeAutoApproved: revSafe.auto_approved,
        reviewerProtectedEscalated: !revProtected.auto_approved,
        designFindings: designRes.finding_count,
        openWithAttached: attachRes.attached_kind,
      };
    },
  );

  await recordCheck(
    "08f-desktop-wave13-product-capabilities",
    "Wave 13 产品能力回归：可编辑执行蓝图、赛马计分板、细粒度上下文钉选剔除与配置溯源、60秒窗口快照路由与旁路侧聊、终端端口嗅探、办公分区引用及超长PDF分页索引、记忆防污染护栏与受控CI自愈",
    async () => {
      const w13 = await driver.call("ui/wave13_probe", {});
      assert.equal(w13.blueprint_enabled_steps, 2);
      assert.equal(w13.blueprint_has_exclusions, true);
      assert.ok(w13.fresh_context_recommend_pct >= 75);
      assert.equal(w13.arena_scorecard, "4f +64/-19 · Verify PASS");
      assert.equal(w13.pinned_item, true);
      assert.equal(w13.dropped_item, true);
      assert.ok(w13.config_layer_count >= 3);
      assert.equal(w13.compaction_max_tokens, 4096);
      assert.equal(w13.appshot_attached_active, true);
      assert.equal(w13.side_chat_has_quote, true);
      assert.equal(w13.sniffed_localhost_url, "http://localhost:4173/app");
      assert.equal(w13.office_region_token, "@budget.xlsx#Q4!A1:E20");
      assert.equal(w13.paged_pdf_active, true);
      assert.equal(w13.csv_exported, true);
      assert.equal(w13.untrusted_memory_skipped, true);
      assert.equal(w13.pr_viewed_invalidated_on_new_sha, true);
      assert.equal(w13.ci_halted_on_repeat_error, true);
      return w13;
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
