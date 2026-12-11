import { bindSpeedTooltips, speedSeriesParser } from './model-speed.js';
import {loadApiContractRenderer} from '../api-contract.js';
import NATIVE_PROVIDERS from '../../../providers/presets.json' with {type:'json'};
import { catalogNodes, modelCatalog } from './model-catalog.js';
import {apiError,authenticatedFetch,isTemporaryReadFailure,lanBaseURL} from '../http-client.js';
import {vosAccessPrefix} from '../vos-path.js';
import {recordDiagnostic,isSessionError,userErrorMessage} from '../diagnostics.js';
import { createGatewayI18n } from './locale.js';
import { classifyModelTest, lastModelTest, modelTestScope, rememberModelTest, resultLabels, reachabilityLabels, upstreamHost } from './model-test.js';
import { loadBrowserRust, loadPlaygroundStreamParser } from './playground-stream.js';
import { CAPABILITIES, ENDPOINTS, PROVIDER_PRESETS, replaceProviderCatalog, modelOptions } from './model-options.js';
export function mountGateway(root, options) {
const {effectiveMetadata, systemOneRequest, validateProviderAddress} = modelOptions(options.browserRust);
const {groupCatalog, sourceLabel, catalogNodeNames} = modelCatalog(options.browserRust);
const i18n = createGatewayI18n(root, options.locale);
const VRouterI18n = i18n;
const VRouterOIDC = { accessToken: options.token, clear: options.clearToken };
i18n.apply();
// V-Router management UI. Vanilla JS, no build step.
"use strict";

// Same-origin absolute paths routed by the VOS Traefik gateway:
//   /app/com.ictrek.v-router/  -> this page
//   /api/com.ictrek.v-router/  -> gateway backend
const API = options.apiBase;
const STUDIO_API = vosAccessPrefix(API) + "/api/com.ictrek.image-studio/api/v1";
const VOICE_API = "/api/v1/voice";

const $ = (id) => root.getElementById(id);
const esc = (s) =>
  String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

const COPY_SVG =
  '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15V5a2 2 0 0 1 2-2h10"/></svg>';

const TAB_TITLES = { overview: "总览", models: "模型", upstreams: "上游", playground: "试聊", apidoc: "API 文档" };
const PG_ENDPOINTS = [
  { id: "chat", path: "/chat/completions", label: "Chat Completions", stream: true },
  { id: "responses", path: "/responses", label: "Responses", stream: true },
  { id: "messages", path: "/messages", label: "Anthropic Messages", stream: true },
  { id: "completions", path: "/completions", label: "Text Completions", stream: true },
  { id: "embeddings", path: "/embeddings", label: "Embeddings", stream: false },
  { id: "images", path: "/images/generations", label: "Image Generations", stream: false },
  { id: "videos", path: "/videos/generations", label: "Video Generations", stream: false },
  { id: "decisions", path: "/decisions", label: "OpenAI Decisions", stream: false },
  { id: "systemone", path: "/systemone", label: "System One (Jev)", stream: false },
];


const app = {
  element: id => root.getElementById(id),
  state: { status: null, models: [], upstreams: [], studioPlacements: [], voicePlacements: [], usage: null, usagePeriod: "day", usageQuery: "", usageSort: "total_tokens", tab: "overview", timer: null },

  // ---------- api ----------
  gatewayKey() {
    return localStorage.getItem("v-router-key") || "";
  },
  authHeaders: async function () {
    const headers = {};
    const token = await VRouterOIDC.accessToken();
    if (token) {
      headers["Authorization"] = "Bearer " + token;
    } else if (this.gatewayKey()) {
      headers["Authorization"] = "Bearer " + this.gatewayKey();
    }
    return headers;
  },
  async api(method, path, body, raw = false) {
    const res = await authenticatedFetch(API + path, {
      method, headers: body === undefined ? undefined : {"Content-Type":"application/json"},
      body: body === undefined ? undefined : JSON.stringify(body),
    }, {
      token: async () => await VRouterOIDC.accessToken() || this.gatewayKey(),
      clearToken: token => { if (token !== this.gatewayKey()) VRouterOIDC.clear(token); },
    });
    if (raw) return res;
    const text = await res.text();
    let data = null;
    try { data = text ? JSON.parse(text) : null; } catch {
      if (res.ok) {
        const sourceMessage = "网关返回了无效的 JSON 响应，请检查服务和访问路径。";
        const err = new Error(VRouterI18n.t(sourceMessage));
        err.sourceMessage = sourceMessage;
        throw err;
      }
      data = null;
    }
    if (!res.ok) {
      const err = apiError(data,res.status);
      throw err;
    }
    return data;
  },

  showError(html, retryFn) {
    const el = $("errorBanner");
    this.errorRetry = retryFn;
    VRouterI18n.bind(el, "innerHTML", () => {
      const message = typeof html === "function" ? html() : html;
      return message + (retryFn ? `<button class="btn" onclick="app.errorRetry()">${VRouterI18n.t("重试登录")}</button>` : "");
    });
    el.hidden = !(typeof html === "function" ? html() : html);
  },
  toast(msg) {
    const el = $("toast");
    el.textContent = msg;
    el.classList.add("show");
    setTimeout(() => el.classList.remove("show"), 2000);
  },
  async copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
      this.toast(VRouterI18n.t("已复制"));
    } catch {
      this.toast(VRouterI18n.t("复制失败，请手动选择复制"));
    }
  },

  // ---------- lifecycle ----------
  async start() {
    bindSpeedTooltips($("modelSpeedBody"));
    this.renderProviderPresets($("ufPreset"));
    this.renderProviderPresets($("regPreset"));
    $("apiKeyInput").addEventListener("change", (e) => {
      localStorage.setItem("v-router-key", e.target.value.trim());
      this.refresh();
    });
    root.querySelectorAll("#nav button").forEach((btn) => {
      btn.addEventListener("click", () => this.switchTab(btn.dataset.tab));
    });
    $("pgModel").addEventListener("change", () => this.renderPlaygroundEndpoints());
    $("pgUpstream").addEventListener("change", () => this.renderPlaygroundPlacement());
    $("pgEndpoint").addEventListener("change", () => {
      this.renderPlaygroundUpstreams();
      this.updatePlaygroundMode();
    });
    $("pgInput").addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey && !e.isComposing && e.keyCode !== 229) {
        e.preventDefault();
        if (!e.repeat && !this.pgRequest) this.pgSend();
      }
    });
    await this.refresh();
    this.state.timer = setInterval(() => {
      if (options.visible() && !document.hidden && this.state.tab !== "playground" && this.state.tab !== "apidoc") this.refresh();
    }, 15000);
  },

  // 401 diagnostics: distinguish "userinfo unreachable" (config) from
  // "no/invalid token" (login) and guide the fix.
  async diagnoseAuthFailure() {
    let probe = null;
    try {
      probe = await this.api("GET", "/api/v1/auth-probe");
    } catch {}
    const inVOS = window.parent !== window;
    if (probe && !probe.oidc_reachable) {
      this.showError(
        () => `<div>${VRouterI18n.t("登录服务不可达")}：${VRouterI18n.t("网关无法连接")} VOS ${VRouterI18n.t("用户信息服务")}（<span class="mono">${esc(probe.oidc_error || "unknown error")}</span>）。` +
          `${VRouterI18n.t("请尝试重新安装本应用")}（${VRouterI18n.t("使")} OIDC ${VRouterI18n.t("客户端重新注册")}），${VRouterI18n.t("或检查")} VOS_OIDC_USERINFO_URL / VOS_HOST_GW_IP ${VRouterI18n.t("配置")}。</div>`,
      );
      return;
    }
    if (!inVOS) {
      this.showError(
        () => VRouterI18n.t("<div>当前为外部访问模式：管理接口需要 VOS 用户身份或网关 API Key。请填写右上角 API Key，或通过 VOS 侧边栏打开本页面。</div>"),
      );
      $("apiKeyInput").hidden = false;
      return;
    }
    this.showError(() => VRouterI18n.t("<div>已连接 VOS，但未获取到有效登录态，可重试静默登录。</div>"), async () => {
      VRouterOIDC.clear();
      $("errorBanner").hidden = true;
      await this.refresh();
    });
  },

  async refresh() {
    try {
      const [status, models, upstreams, usage, providerCatalog, identity] = await Promise.all([
        this.api("GET", "/api/v1/status"),
        this.api("GET", "/api/v1/models"),
        this.api("GET", "/api/v1/upstreams"),
        this.api("GET", "/api/v1/usage?period=" + encodeURIComponent(this.state.usagePeriod)),
        this.providerCatalogPromise ||= this.api("GET", "/api/v1/provider-catalog").catch(()=>null),
        this.api("GET", "/api/v1/auth/me").catch(()=>null),
      ]);
      if(providerCatalog?.providers&&this.providerCatalogRevision!==providerCatalog.revision){
        replaceProviderCatalog(providerCatalog.providers);this.providerCatalogRevision=providerCatalog.revision;
        for(const id of ['ufPreset','regPreset']){const select=$(id),value=select.value;this.renderProviderPresets(select);select.value=value;}
      }
      const admin = status.is_admin === true;
      this.state = {
        ...this.state,
        status,
        models: models.models,
        domainCatalog: models.domain_catalog || [],
        upstreams: upstreams.upstreams,
        usage,
        testScope: modelTestScope(API, identity),
        budgets: admin ? this.state.budgets : [],
      };
      this.showError("");
      if(this.state.tab==='models') {
        void this.checkUnavailableServices();
        void this.loadCatalogNodes();
      }
      this.renderAll();
      if (this.state.tab === "apidoc") this.renderApiDoc();
      if (admin) this.loadBudgets();
      void this.loadStudioPlacements();
      void this.loadVoicePlacements();
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      if (err.status === 401) {
        this.renderUser(null);
        recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_refresh");
        this.showError("");
        return;
      }
      this.showError(() => VRouterI18n.t("加载失败：") + esc(VRouterI18n.t(err.sourceMessage || err.message)));
    }
  },

  async loadCatalogNodes() {
    const sequence = this.catalogSequence = (this.catalogSequence || 0) + 1;
    const read = path => this.api('GET', '/scheduler/api/v1/' + path).then(result => result?.data).catch(() => null);
    const admin = this.state.status?.is_admin;
    const needsRuntime = this.state.upstreams.some(upstream => upstream.source === 'modelinfer');
    const [inventory, deployments, runtime] = await Promise.all([
      read('managed-nodes'),
      admin ? read('backend-deployments') : null,
      admin && needsRuntime ? read('inference/runtime/deployments?page_size=100') : null,
    ]);
    let instances = runtime?.data || [];
    if (runtime?.pages > 1) {
      const pages = await Promise.all(Array.from({length: Math.min(runtime.pages, 10) - 1}, (_, index) =>
        read(`inference/runtime/deployments?page_size=100&page_num=${index + 2}`)));
      instances = instances.concat(pages.flatMap(page => page?.data || []));
    }
    if (sequence !== this.catalogSequence || this.disposed) return;
    this.catalogNodeContext = catalogNodes(inventory || {}, deployments?.items, options.configuredNodes?.(), instances);
    this.renderModels();
  },

  async studioGet(path, signal) {
    const response = await authenticatedFetch(STUDIO_API + path, {method:"GET", signal}, {
      token: VRouterOIDC.accessToken,
      clearToken: VRouterOIDC.clear,
    });
    if (!response.ok) throw apiError(await response.json().catch(()=>null),response.status);
    return response.json();
  },

  async loadStudioPlacements() {
    const sequence = this.studioSequence = (this.studioSequence || 0) + 1;
    let rows = [];
    if (API && this.state.models.some(model=>model.upstream_id==="app-image-studio")) {
      try {
        if (await VRouterOIDC.accessToken()) {
          const data = await this.studioGet("/compute/placements");
          if (Array.isArray(data)) rows = data.filter(row=>
            typeof row.model_id==="string" && typeof row.deployment_id==="string" && /^[0-9a-f]{32}$/.test(row.deployment_id));
        }
      } catch {}
    }
    if (sequence !== this.studioSequence) return;
    this.state.studioPlacements = rows;
    this.renderModels();
    this.renderPlaygroundPlacement();
  },

  async loadVoicePlacements() {
    const sequence = this.voiceSequence = (this.voiceSequence || 0) + 1;
    let rows = [];
    if (API && this.state.models.some(model => model.upstream_id === "app-v-voice")) {
      try {
        if (await VRouterOIDC.accessToken()) {
          const response = await authenticatedFetch(API + VOICE_API + "/compute/placements", {method:"GET"}, {
            token: VRouterOIDC.accessToken,
            // This optional probe can be rejected by V-Voice even when the gateway session is valid.
          });
          if (response.ok) {
            const data = await response.json();
            if (Array.isArray(data.items)) rows = data.items.filter(row =>
              row.task_type === "voice.transcribe" && typeof row.model_id === "string" &&
              /^[0-9a-f]{32}$/.test(row.deployment_id) && typeof row.node_id === "string" &&
              typeof row.executor_id === "string");
          }
        }
      } catch {}
    }
    if (sequence !== this.voiceSequence) return;
    this.state.voicePlacements = rows;
    this.renderModels();
  },

  catalogPlacementsFor(model) {
    if (model.upstream_id === "app-v-voice") {
      if (model.execution_placement?.deployment_id) return [];
      return this.state.voicePlacements.filter(row => row.model_id === model.id &&
        !this.state.models.some(entry => entry.upstream_id === model.upstream_id &&
          entry.id === model.id && entry.execution_placement?.deployment_id === row.deployment_id));
    }
    if (model.execution_placement?.deployment_id) return [];
    return this.studioPlacementsFor(model.qualified, model.upstream_id).filter(placement =>
      !this.state.models.some(row => row.upstream_id === model.upstream_id && row.id === model.id &&
        row.execution_placement?.deployment_id === placement.deployment_id));
  },

  studioPlacementsFor(qualified, upstreamId) {
    if (upstreamId !== "app-image-studio") return [];
    const model=this.state.models.find(row=>row.qualified===qualified&&row.upstream_id===upstreamId);
    if (!model) return [];
    const byNode=new Map();
    for (const item of this.state.studioPlacements) {
      const node=item.node_id || item.deployment_id;
      if (item.model_id===model.id && !byNode.has(node)) byNode.set(node,item);
    }
    return [...byNode.values()];
  },

  studioPlacementName(item) {
    return item.node_name || `${VRouterI18n.t("计算节点")} ${Math.max(1,this.state.studioPlacements.indexOf(item)+1)}`;
  },

  renderPlacementOptions(select, rows, choice) {
    VRouterI18n.bind(select,"innerHTML",()=>`<option value="">${VRouterI18n.t("默认位置")}</option>` +
      rows.map(item=>`<option value="${esc(item.deployment_id)}">${esc(this.studioPlacementName(item))}</option>`).join(""));
    select.value=rows.some(row=>row.deployment_id===choice)?choice:"";
  },

  renderPlaygroundPlacement() {
    const select=$("pgPlacement");
    const target=this.pgPlacementTarget;
    for (const id of ["pgModel","pgUpstream"]) $(id).disabled=Boolean(target);
    $("pgEndpoint").disabled=Boolean(target?.id);
    $("pgFixedPlacementField").hidden=!target;
    VRouterI18n.bind($("pgFixedPlacementName"),"textContent",()=>target?.name || VRouterI18n.t("主节点"));
    const rows=this.playgroundEndpoint()?.id==="images"
      ? this.studioPlacementsFor($("pgModel").value,$("pgUpstream").value) : [];
    $("pgPlacementField").hidden=Boolean(target)||!rows.length;
    this.renderPlacementOptions(select,rows,target ? target.id : select.value);
  },

  // Budgets live behind the controller and can be much slower than the gateway
  // itself; load them after the first paint instead of blocking the page.
  async loadBudgets() {
    const seq = this.budgetSeq = (this.budgetSeq || 0) + 1;
    let items = [];
    try {
      const r = await this.api("GET", "/scheduler/api/v1/model-budgets");
      items = r?.data?.items || [];
    } catch {}
    if (seq !== this.budgetSeq) return;
    this.state.budgets = items;
    this.renderModels();
  },

  switchTab(tab) {
    tab = tab === 'upstreams' ? 'models' : tab;
    if (tab !== 'playground' && this.pgPlacementTarget) {
      this.pgPlacementTarget=null;
      $("pgPlacement").value="";
    }
    this.state.tab = tab;
    if (tab === 'playground') options.select(tab);
    VRouterI18n.bind($("pageTitle"), "textContent", () => VRouterI18n.t(TAB_TITLES[tab] || tab));
    root.querySelectorAll("#nav button").forEach((b) => b.classList.toggle("active", b.dataset.tab === tab));
    root.querySelectorAll(".tab").forEach((el) => (el.hidden = el.id !== "tab-" + tab));
    if (tab === 'models') void this.loadCatalogNodes();
    if (tab === "playground") this.renderPlaygroundOptions();
    if (tab === "apidoc") this.renderApiDoc();
  },

  changeUsagePeriod(period) {
    this.state.usagePeriod = period;
    this.refresh();
  },

  changeUsageQuery(query) {
    this.state.usageQuery = query.trim().toLowerCase();
    this.renderOverview();
  },

  changeUsageSort(sort) {
    this.state.usageSort = sort;
    this.renderOverview();
  },

  // ---------- rendering ----------
  renderAll(preservePlayground = false) {
    this.renderUser(this.state.status);
    this.renderHero();
    this.renderOverview();
    this.renderModels();
    this.renderUpstreams();
    if (this.state.tab === "playground" && !preservePlayground) this.renderPlaygroundOptions();
    if (this.state.status && this.state.status.key_required) $("apiKeyInput").hidden = false;
  },

  renderUser(status) {
    const chip = $("userChip"), offline = $("userOffline");
    const user = status?.user;
    $("pgForceRow").hidden = options.administrator?.() !== true;
    if (options.administrator?.() !== true) $("pgForceAdmission").checked = false;
    if (user) {
      chip.hidden = false; offline.hidden = true;
      $("userName").textContent = user;
      $("userAvatar").textContent = (user[0] || "?");
      VRouterI18n.bind($("userRole"), "textContent", () => status.is_admin ? VRouterI18n.t("管理员 · 网关 Key") : VRouterI18n.t("VOS 用户"));
    } else {
      chip.hidden = true; offline.hidden = false;
    }
    VRouterI18n.bind($("brandVersion"), "textContent", () => status?.version ? "v" + status.version : VRouterI18n.t("版本不可用"));
  },

  renderHero() {
    const st = this.state.status;
    if (!st) return;
    const bases = st.base_urls || {};
    const healthy = st.upstreams_healthy > 0;
    VRouterI18n.bind($("overviewHero"), "innerHTML", () => `
      <div class="eyebrow">ONE ENDPOINT. EVERY MODEL.</div><h2><span class="dot ${healthy ? "ok" : "bad"}"></span>${healthy ? VRouterI18n.t("网关运行中") : VRouterI18n.t("暂无健康上游")}</h2>
      <div class="hero-sub">${st.upstreams_healthy}/${st.upstreams_total} ${VRouterI18n.t("个上游健康")} · ${st.models} ${VRouterI18n.t("个模型可用")} · ${
        st.user ? `${VRouterI18n.t("已登录")} ${esc(st.user)}` : VRouterI18n.t("内网免鉴权模式")
      }</div>
      <div class="hero-endpoints">
        ${chipWithCopy(VRouterI18n.t("VOS 内"), bases.internal)}
        ${chipWithCopy(VRouterI18n.t("局域网调用"), lanBaseURL(bases))}
        ${chipWithCopy(VRouterI18n.t("同域接入"), bases.same_origin || API + "/v1")}
      </div>`);
    root.querySelectorAll("#overviewHero .copy").forEach((btn, i) => {
      btn.onclick = () => this.copyText([bases.internal, lanBaseURL(bases), bases.same_origin || API + "/v1"][i]);
    });
  },

  renderOverview() {
    const st = this.state.status;
    if (!st) return;
    const fmt = (iso) => (iso ? iso.replace("T", " ").slice(5, 16) : "");
    VRouterI18n.bind($("overviewStats"), "innerHTML", () => [
      stat(iconServer(), `${st.upstreams_healthy}<span class="unit">/${st.upstreams_total}</span>`, VRouterI18n.t("健康上游")),
      stat(iconLayers(), st.models, VRouterI18n.t("可用模型")),
      stat(iconActivity(), st.requests_total, `${VRouterI18n.t("累计请求")}<div class="hint" style="margin-top:2px">${VRouterI18n.t("自")} ${esc(fmt(st.usage_since))}</div>`),
      stat(iconTimer(), (this.state.usage?.totals?.latency_ms_avg ?? 0) + " ms", VRouterI18n.t("平均延迟")),
    ].join(""));

    const usage = this.state.usage;
    const activePeriod = usage?.period || this.state.usagePeriod;
    root.querySelectorAll(".usage-period button").forEach((button) => {
      const active = button.dataset.period === activePeriod;
      button.classList.toggle("active", active);
      button.setAttribute("aria-pressed", String(active));
    });
    $("usageSort").value = this.state.usageSort;
    const totals = usage?.totals || {};
    const token = (v, n) => v?.usage_requests ? Number(v[n] || 0).toLocaleString() : "—";
    const coverage = totals.requests ? `${totals.usage_requests || 0}/${totals.requests} ${VRouterI18n.t("个请求上报")} Token` : VRouterI18n.t("暂无请求");
    VRouterI18n.bind($("usageCoverage"), "textContent", () => `${coverage}${usage?.since ? ` · ${VRouterI18n.t("自")} ${fmt(usage.since)}` : ""}`);
    VRouterI18n.bind($("usageSummary"), "innerHTML", () => [
      [VRouterI18n.t("输入 Token"), token(totals, "input_tokens"), VRouterI18n.t("发送给模型")],
      [VRouterI18n.t("输出 Token"), token(totals, "output_tokens"), VRouterI18n.t("模型生成")],
      [VRouterI18n.t("总 Token"), token(totals, "total_tokens"), VRouterI18n.t("输入与输出合计")],
      [VRouterI18n.t("请求数"), Number(totals.requests || 0).toLocaleString(), totals.errors ? `${totals.errors} ${VRouterI18n.t("个失败")}` : VRouterI18n.t("全部正常")],
    ].map(([label, value, hint]) => `<div class="usage-kpi"><div class="usage-kpi-label">${label}</div><div class="usage-kpi-value">${value}</div><div class="usage-kpi-hint">${hint}</div></div>`).join(""));
    const matches = ([key, value]) => !this.state.usageQuery || `${key} ${value.name || ""}`.toLowerCase().includes(this.state.usageQuery);
    const sorted = (entries) => entries.filter(matches).sort((a, b) => {
      if (this.state.usageSort === "name") return a[0].localeCompare(b[0]);
      return Number(b[1][this.state.usageSort] || 0) - Number(a[1][this.state.usageSort] || 0) || a[0].localeCompare(b[0]);
    });
    const per = sorted(Object.entries(usage?.per_model || {}).map(([id, value]) => [id, {...value, name: this.modelLabel(id)}]));
    VRouterI18n.bind($("usageSince"), "textContent", () => usage?.since ? VRouterI18n.t("（自 ") + fmt(usage.since) + "）" : "");
    VRouterI18n.bind($("usagePerModel"), "innerHTML", () => per.length
      ? table(
          [VRouterI18n.t("模型"), VRouterI18n.t("请求"), VRouterI18n.t("输入"), VRouterI18n.t("输出"), VRouterI18n.t("合计"), VRouterI18n.t("Token 上报"), VRouterI18n.t("失败"), VRouterI18n.t("平均延迟")],
          per.map(([, v]) => [
            `<span class="mono">${esc(v.name)}</span>`,
            v.requests,
            token(v, "input_tokens"),
            token(v, "output_tokens"),
            token(v, "total_tokens"),
            `${v.usage_requests || 0}/${v.requests}`,
            v.errors ? `<span class="pill bad">${v.errors}</span>` : "0",
            v.latency_ms_avg + " ms",
          ]),
          [false, true, true, true, true, true, true, true],
        )
      : `<div class="empty">${this.state.usageQuery ? VRouterI18n.t("没有符合筛选条件的模型") : VRouterI18n.t("暂无请求记录")}</div>`);

    const perUpstream = sorted(Object.entries(usage?.per_upstream || {}));
    VRouterI18n.bind($("usagePerUpstream"), "innerHTML", () => perUpstream.length
      ? table(
          [VRouterI18n.t("上游"), VRouterI18n.t("请求"), VRouterI18n.t("输入"), VRouterI18n.t("输出"), VRouterI18n.t("合计"), VRouterI18n.t("Token 上报"), VRouterI18n.t("失败")],
          perUpstream.map(([k, v]) => [
            `${esc(v.name || k)}<div class="hint mono">${esc(k)}</div>`,
            v.requests,
            token(v, "input_tokens"),
            token(v, "output_tokens"),
            token(v, "total_tokens"),
            `${v.usage_requests || 0}/${v.requests}`,
            v.errors ? `<span class="pill bad">${v.errors}</span>` : "0",
          ]),
          [false, true, true, true, true, true, true],
        )
      : `<div class="empty">${this.state.usageQuery ? VRouterI18n.t("没有符合筛选条件的上游") : VRouterI18n.t("暂无上游请求记录")}</div>`);

    const perUser = Object.entries(usage?.per_user || {});
    VRouterI18n.bind($("usagePerUser"), "innerHTML", () => perUser.length
      ? table(
          [VRouterI18n.t("用户"), VRouterI18n.t("请求"), VRouterI18n.t("失败"), VRouterI18n.t("平均延迟")],
          perUser.map(([k, v]) => [
            `<span class="pill kind">${esc(k)}</span>`,
            v.requests,
            v.errors ? `<span class="pill bad">${v.errors}</span>` : "0",
            v.latency_ms_avg + " ms",
          ]),
          [false, true, true, true],
        )
      : `<div class="empty">${VRouterI18n.t("暂无用户请求记录")}</div>`);

    const recent = usage?.recent || [];
    VRouterI18n.bind($("usageRecent"), "innerHTML", () => recent.length
      ? table(
          [VRouterI18n.t("时间"), VRouterI18n.t("用户"), VRouterI18n.t("模型"), VRouterI18n.t("上游"), VRouterI18n.t("接口"), VRouterI18n.t("输入"), VRouterI18n.t("输出"), VRouterI18n.t("状态"), VRouterI18n.t("延迟"), VRouterI18n.t("流式")],
          recent.slice(0, 30).map((r) => [
            `<span class="mono">${esc(fmt(r.time))}</span>`,
            `<span class="pill kind">${esc(r.user)}</span>`,
            `<span class="mono">${esc(this.modelLabel(r.model, r.upstream_id))}</span>`,
            esc(r.upstream_name),
            esc(r.endpoint),
            r.usage_reported ? Number(r.input_tokens || 0).toLocaleString() : "—",
            r.usage_reported ? Number(r.output_tokens || 0).toLocaleString() : "—",
            r.status < 400 ? `<span class="pill ok">${r.status}</span>` : `<span class="pill bad">${r.status}</span>`,
            r.latency_ms + " ms",
            r.stream ? VRouterI18n.t("是") : VRouterI18n.t("否"),
          ]),
          [false, false, false, false, false, true, true, false, true, false],
        )
      : `<div class="empty">${VRouterI18n.t("暂无请求记录")}</div>`);
  },

  catalogQuery: '',
  catalogGrouping: 'upstream',
  catalogOpen: new Set(),
  catalogActionOpen: new Set(),
  rememberCatalogAction(key,open) {open?this.catalogActionOpen.add(key):this.catalogActionOpen.delete(key);},
  rememberCatalogGroup(key, open) {
    if (this.catalogQuery.trim()) return;
    open ? this.catalogOpen.add(key) : this.catalogOpen.delete(key);
  },
  updateCatalogQuery(value) { this.catalogQuery = value; this.renderModels(); },
  updateCatalogGrouping(value) { this.catalogGrouping = value; this.renderModels(); },
  async checkUnavailableServices() {
    if (!options.unavailableServices || Date.now() - (this.lastServiceCheck || 0) < 30000) return;
    this.lastServiceCheck = Date.now();
    try {
      const services = await options.unavailableServices();
      if (this.disposed) return;
      const notice = $("catalogNotice");
      VRouterI18n.bind(notice, "innerHTML", () => services.length ? `<p>${VRouterI18n.t("以下推理后端暂不可用，可查看状态并决定是否启动。")}</p>${
        services.map(({id,name}) => `<button class="btn" type="button" onclick="app.openUnavailableService(${jsArg(id)})">${esc(name)} · ${VRouterI18n.t("查看后端")}</button>`).join("")
      }` : "");
      notice.hidden = services.length === 0;
    } catch { /* Inventory refresh will retry without clearing the previous result. */ }
  },
  openUnavailableService(id) { options.openService?.(id); },
  upstreamCatalogActions(u) {
    if (u.virtual) return `<button class="btn primary" onclick="app.openAutoRouting()">${VRouterI18n.t('配置候选与策略')}</button>`;
    if (u.manageable === false) return `<span class="hint">${VRouterI18n.t('由所属应用管理')} · ${VRouterI18n.t('只读')}</span>`;
    const actions=[];
    if (this.state.upstreams.some(item=>item.id===u.id)) actions.push(`<button class="btn" onclick="app.openRouting(${jsArg(u.id)})">${VRouterI18n.t('放行与路由')}</button>`);
    if (u.source === 'api') {
      actions.push(`<button class="btn" onclick="app.openUpstreamDialog(${jsArg(u.id)})">${VRouterI18n.t('编辑上游')}</button>`);
      actions.push(`<button class="btn" onclick="app.refreshUpstream(${jsArg(u.id)})">${VRouterI18n.t('刷新模型')}</button>`);
      actions.push(`<details class="catalog-actions"><summary>${VRouterI18n.t('更多操作')}</summary><div><button class="btn danger" onclick="app.deleteUpstream(${jsArg(u.id)},${jsArg(u.name)})">${VRouterI18n.t('删除上游')}</button></div></details>`);
    } else if(u.source === 'registered') {
      actions.push(`<details class="catalog-actions"><summary>${VRouterI18n.t('更多操作')}</summary><div><button class="btn danger" onclick="app.unregisterService(${jsArg(u.id)},${jsArg(u.name)})">${VRouterI18n.t('注销')}</button></div></details>`);
    } else if(['v-scheduler','model-hub'].includes(u.source)) actions.push(`<button class="btn" onclick="app.openWeightManagement()">${VRouterI18n.t('管理推理服务')}</button>`);
    else actions.push(`<span class="hint">${VRouterI18n.t('由所属应用管理')}</span>`);
    return actions.join('');
  },
  openAutoRouting() {options.select('auto');},
  openWeightManagement() {options.select('model-hub');},
  openSingleModelDialog() {
    this.openUpstreamDialog();
    this.singleModelAddition=true;
    $('ufSingleKind').innerHTML = modelKindOptions("");
    setChoices($('ufSingleCapabilities'), CAPABILITIES, []);
    setChoices($('ufSingleEndpoints'), ENDPOINTS, []);
    $('ufSingleReasoning').value = '';
    this.updateUpstreamProtocol();
    VRouterI18n.bind($('upstreamDialogTitle'),'textContent',()=>VRouterI18n.t('添加单个模型'));
    $('ufAllowProbeFailure').checked=true;
    $('ufTestModel').focus();
  },
  renderModels() {
    const groups=groupCatalog(this.state.upstreams,this.state.models,this.catalogGrouping,this.catalogQuery,label=>VRouterI18n.t(label),this.catalogNodeContext);
    const rows=groups.flatMap(group=>group.upstreams.flatMap(upstream=>upstream.catalogModels.map(model=>{
      const placements=this.catalogPlacementsFor(model);
      const ownPlacement=model.virtual ? undefined : model.execution_placement;
      return {upstream,model,placements,rendered:[ownPlacement,...placements]};
    })));
    const names=catalogNodeNames(rows.flatMap(row=>row.rendered.map(placement=>({
      upstream:{id:row.upstream.id,name:row.upstream.name,source:row.upstream.source,kind:row.upstream.kind,base_url:row.upstream.base_url},
      model:{id:row.model.id,execution_placement:row.model.execution_placement},
      placement,
    }))),this.catalogNodeContext);
    const nodeRows=new Map();
    let offset=0;
    for(const row of rows){
      const labels=names.slice(offset,offset+row.rendered.length);
      nodeRows.set(row.model,{placements:row.placements,labels});
      offset+=row.rendered.length;
    }
    VRouterI18n.bind($('catalogCount'),'textContent',()=>`${groups.length} ${VRouterI18n.t('个来源')} · ${groups.reduce((sum,g)=>sum+g.count,0)} ${VRouterI18n.t('个模型')}`);
    VRouterI18n.bind($('modelsTable'),'innerHTML',()=>groups.length ? groups.map(group=>`
      <details class="catalog-group" data-group="${esc(group.key)}" ${this.catalogOpen.has(group.key)||this.catalogQuery.trim() ? 'open' : ''} ontoggle="if(this.isConnected) app.rememberCatalogGroup(${jsArg(group.key)},this.open)">
        <summary><span class="source-mark">${esc(VRouterI18n.t(group.name).slice(0,1).toUpperCase())}</span><span class="source-heading"><strong>${esc(VRouterI18n.t(group.name))}</strong><small>${group.upstreams.length===1 ? esc(group.upstreams[0].base_url || VRouterI18n.t(sourceLabel(group.upstreams[0].source))) : `${group.upstreams.length} ${VRouterI18n.t('个上游')}`}</small></span><span class="source-count">${group.count} ${VRouterI18n.t('个模型')}</span>${group.upstreams.length===1 ? this.upstreamStatusPill(group.upstreams[0]) : ''}</summary>
        <div class="catalog-group-body">${group.upstreams.map(u=>`<section class="catalog-upstream"><div class="source-toolbar"><div><strong>${esc(VRouterI18n.t(u.name||u.id))}</strong><span class="pill">${esc(VRouterI18n.t(sourceLabel(u.source)))}</span>${u.virtual ? `<p class="hint">${VRouterI18n.t('Auto 根据候选模型与策略选型，无需独立服务地址。候选留空时自动选择；指定后仅使用已选模型。')}</p>` : `<code>${esc(u.base_url||VRouterI18n.t('来源未提供地址'))}</code><small>${esc(u.protocol||'')} · ${u.routing?.direct ? VRouterI18n.t('直接放行') : `${VRouterI18n.t('路由权重')} ${u.routing?.weight||1} · ${VRouterI18n.t('并发上限')} ${u.routing?.max_inflight||VRouterI18n.t('不限')}`}</small>`}</div><div class="source-actions">${this.upstreamCatalogActions(u)}</div></div>${u.catalogModels.length ? this.modelCatalogTable(u,nodeRows) : `<p class="empty">${VRouterI18n.t('尚未发现模型，可编辑上游或刷新模型列表。')}</p>`}</section>`).join('')}</div>
      </details>`).join('') : `<div class="catalog-empty"><h3>${VRouterI18n.t(this.catalogQuery?'没有匹配的来源或模型':'先连接一个模型来源')}</h3><p>${VRouterI18n.t('一处配置，VOS 内应用按权限共享使用。')}</p><button class="btn primary" onclick="app.openUpstreamDialog()">${VRouterI18n.t('添加上游')}</button></div>`);
  },
  modelLabel(id, upstreamId) {
    return this.state.models.find(m => m.qualified === id && (!upstreamId || m.upstream_id === upstreamId))?.name || id;
  },

  testResultText(upstream, model) {
    const result = lastModelTest(this.state.testScope, upstream, model);
    const t = key => VRouterI18n.t(key);
    return result ? `${t(resultLabels[result.outcome])} · ${new Date(result.at).toLocaleString(VRouterI18n.locale)}` : t("尚未测试");
  },

  showTestFailure(upstream, result) {
    const host = upstreamHost(upstream?.base_url);
    const name = upstream?.name || upstream?.id;
    const t = key => VRouterI18n.t(key);
    this.pgAppend("error", [
      t(resultLabels[result.outcome]),
      `${t("选中的上游")}：${[name, host].filter(Boolean).join(" · ") || t("未确认")}`,
      `${t("上游可达性")}：${t(reachabilityLabels[result.reachability])}`,
    ].join("\n"));
  },

  modelCatalogTable(upstream,nodeRows) {
    const headers = [
      "模型与能力", "类型", "位置", "执行节点",
      "上游", "资源预算", "操作",
    ];
    return table(headers.map(label => VRouterI18n.t(label)), this.modelCatalogRows(upstream,nodeRows));
  },

  modelCatalogRows(upstream,nodeRows) {
    const admin = this.state.status?.is_admin === true;
    return upstream.catalogModels.flatMap(m=>{
            const budget = this.budgetFor(m);
            const actions = [];
            const {placements,labels} = nodeRows.get(m);
            const deployment = m.execution_placement?.deployment_id && !m.virtual;
            if (!m.short && m.kind !== "service" && (["api", "registered"].includes(m.upstream_source) && m.upstream_manageable !== false || m.metadata_manageable)) {
              actions.push(`<button class="btn" onclick="app.openModelDialog(${jsArg(m.qualified)}, ${jsArg(m.upstream_id)})">${VRouterI18n.t("编辑元数据")}</button>`);
            }
            if (!m.virtual && m.kind !== "service" && !["api", "registered"].includes(m.upstream_source) && m.upstream_manageable) {
              actions.push(`<button class="btn" onclick="app.openModelDomains(${jsArg(m.qualified)}, ${jsArg(m.upstream_id)})">${VRouterI18n.t("适用领域")}</button>`);
            }
            if (m.visibility_manageable && m.kind !== "service") {
              actions.push(`<button class="btn" onclick="app.openModelKey(${jsArg(m.upstream_id)}, ${jsArg(m.key_model_id || m.id)})">${VRouterI18n.t("模型访问 Key")}</button>`);
            }
            if (m.upstream_direct && !m.short && m.kind !== "service" && m.upstream_manageable && (admin || m.upstream_source === "api")) {
              actions.push(`<button class="btn" onclick="app.openRouting(${jsArg(m.upstream_id)})">${VRouterI18n.t("放行与路由")}</button>`);
            }
            if (deployment && m.deployment_direct_manageable) {
              const label = m.direct ? "取消放行" : "直接放行";
              actions.push(`<button class="btn" onclick="app.setDeploymentDirect(${jsArg(m.qualified)}, ${!m.direct})">${VRouterI18n.t(label)}</button>`);
            }
            if (admin && !deployment && !m.virtual && !m.upstream_direct && m.kind !== "service") {
              if (m.direct) {
                actions.push(`<button class="btn" onclick="app.setModelDirect(${jsArg(m.upstream_id)}, ${jsArg(m.id)}, false)">${VRouterI18n.t("取消放行")}</button>`);
              } else if (budget && budget.mode === "direct") {
                actions.push(`<button class="btn" onclick="app.restoreBudget(${jsArg(m.qualified)}, ${jsArg(m.upstream_id)})">${VRouterI18n.t("恢复默认")}</button>`);
              } else {
                actions.push(`<button class="btn" onclick="app.setModelDirect(${jsArg(m.upstream_id)}, ${jsArg(m.id)}, true)">${VRouterI18n.t("直接放行")}</button>`);
                actions.push(`<button class="btn" onclick="app.openBudgetDialog(${jsArg(m.qualified)}, ${jsArg(m.upstream_id)})">${VRouterI18n.t("校准预算")}</button>`);
                if (budget && budget.mode !== "automatic") {
                  actions.push(`<button class="btn" onclick="app.restoreBudget(${jsArg(m.qualified)}, ${jsArg(m.upstream_id)})">${VRouterI18n.t("恢复默认")}</button>`);
                }
              }
            }
            const row = (placement,nodeName) => [
              `<span class="mono model-identifier">${esc(m.short ? m.id : (m.name || m.qualified))}</span><div class="model-capability-tags">${(m.capabilities || []).slice(0,4).map(c=>`<span class="capability-tag">${esc(VRouterI18n.t(CAPABILITIES.find(([id])=>id===c)?.[1] || c))}</span>`).join('')}</div><div class="hint">${(m.domains || ['general']).map(id => esc(VRouterI18n.t((this.state.domainCatalog || []).find(d => d.id === id)?.name || id))).join(' · ')}</div>${m.short ? ` <span class="pill kind">${VRouterI18n.t("短名")}</span>` : ""}`,
              ({embedding:"Embedding",chat:VRouterI18n.t("对话"),unknown:VRouterI18n.t("由上游决定"),service:VRouterI18n.t("服务接口")})[m.kind] || esc(m.kind),
              `<span class="pill ${m.upstream_kind}">${kindLabel(m.upstream_kind)}</span>`,
              `<div class="model-execution-node">${esc(VRouterI18n.t(nodeName || (m.upstream_kind === "local" ? "未确认" : "—")))}${placement || deployment ? ` <small class="pill local">${VRouterI18n.t("可调用")}</small>` : ""}</div>`,
              `${esc(VRouterI18n.t(m.upstream_name))}${!placement && !m.short && !m.virtual && m.kind !== 'service' ? `<div class="hint">${esc(VRouterI18n.t("最近一次测试"))} · ${esc(this.testResultText(m.upstream_id, m.id))}</div>` : ''}`,
              deployment && m.direct ? `<span class="pill warn">${VRouterI18n.t("直接放行（部署）")}</span>` : placement || deployment ? VRouterI18n.t("由部署决定") : this.budgetCell(m, budget),
              `<div class="model-row-actions">${!m.short && m.kind !== 'service' && !(placement && m.upstream_id === "app-v-voice") ? `<button type="button" class="btn" onclick="app.tryModel(${jsArg(m.qualified)}, ${jsArg(m.upstream_id)}, ${jsArg(placement?.deployment_id || "")})">${VRouterI18n.t("测试")}</button>` : ''}<button type="button" class="btn" onclick="app.openModelCall(${jsArg(m.qualified)}, ${jsArg(m.upstream_id)}, ${jsArg(placement?.deployment_id || "")})">${VRouterI18n.t("调用方式")}</button>${!placement && !m.short && m.kind !== "service" ? `<button type="button" class="btn" onclick="app.openModelSpeed(${jsArg(m.id)}, ${jsArg(m.upstream_id || 'auto')}, ${jsArg(m.name || m.qualified)})">${VRouterI18n.t("速度趋势")}</button>` : ''}${!placement && actions.length ? `<details class="catalog-actions" ${this.catalogActionOpen.has(m.qualified)?'open':''} ontoggle="app.rememberCatalogAction(${jsArg(m.qualified)},this.open)"><summary>${VRouterI18n.t('模型设置')}</summary><div>${actions.join('')}</div></details>` : ''}</div>`,
            ];
            return [row(null,labels[0]), ...placements.map((placement,index)=>row(placement,labels[index+1]))];
    });
  },

  async openModelSpeed(model, upstream, name) {
    const dialog = $("modelSpeedDialog");
    const request = Symbol();
    this.speedRequest = request;
    $("modelSpeedName").textContent = name;
    VRouterI18n.bind($("modelSpeedBody"), "innerHTML", () => `<p role="status">${VRouterI18n.t("正在加载速度趋势…")}</p>`);
    if (!dialog.open) dialog.showModal();
    try {
      const params = new URLSearchParams({model, upstream_id: upstream});
      const [result, browserRust] = await Promise.all([
        this.api("GET", "/api/v1/model-speed?" + params),
        loadBrowserRust(),
      ]);
      if (this.speedRequest !== request || !dialog.open) return;
      const points = result.points || [];
      VRouterI18n.bind($("modelSpeedBody"), "innerHTML", () =>
        this.renderModelSpeed(points, upstream === "auto", result.throughput_by_concurrency || [], speedSeriesParser(browserRust)));
    } catch (error) {
      if (this.speedRequest === request && dialog.open) {
        $("modelSpeedBody").innerHTML = `<p role="alert">${esc(userErrorMessage(error))}</p>`;
      }
    }
  },
  renderModelSpeed(points, auto, throughput, speedSeries) {
    const t = VRouterI18n.t;
    if (!points.length) return `<p class="empty">${t("暂无可测量的流式调用。发起一次流式请求后再查看。")}</p>`;
    const fmt = value => Number.isFinite(value) ? new Intl.NumberFormat(VRouterI18n.locale, {maximumFractionDigits: 2}).format(value) : "—";
    const time = value => new Date(value).toLocaleString(VRouterI18n.locale);
    const source = p => [p.upstream_id, p.model].join(" / ");
    const chart = (metric, title, unit, css) => {
      const {dots, segments, max} = speedSeries(points, metric);
      return `<section class="speed-graph ${css}"><h4>${t(title)} <small>${unit}</small></h4>${dots.length ? `
        <div class="speed-chart-area"><div class="speed-y"><span>${fmt(max)}</span><span>0</span></div>
        <svg viewBox="0 0 700 130" role="group" aria-label="${esc(t(title))}">
          <path class="speed-axis" d="M8 8H692 M8 65H692 M8 122H692"/>
          ${segments.filter(segment => segment.length > 1).map(segment => `<polyline points="${segment.map(dot => dot.x + ',' + dot.y).join(' ')}"/>`).join('')}
          ${dots.map(dot => {
            const point = points[dot.index];
            const value = fmt(dot.value) + " " + unit;
            const context = `${t("调用序号")} ${dot.index + 1} · ${time(point.time)}` + (auto ? " · " + source(point) : "");
            return `<circle cx="${dot.x}" cy="${dot.y}" r="4" tabindex="0" role="img"
              aria-label="${esc(t(title) + ": " + value + " · " + context)}"
              data-speed-point="${esc(value)}" data-speed-context="${esc(context)}"/>`;
          }).join('')}
        </svg><div class="speed-tooltip" aria-hidden="true" hidden><strong></strong><span></span></div></div>
        <div class="speed-call-axis"><span>${points.length > 1 ? 1 : ""}</span><span>${t("调用序号")}${points.length === 1 ? " 1" : ""}</span><span>${points.length > 1 ? points.length : ""}</span></div>
      ` : `<p class="empty">${t("暂无此指标的数据。")}</p>`}</section>`;
    };
    const aggregate = `<section class="speed-graph"><h4>${t("各并发档的总吞吐速度")}</h4>${
      throughput.length ? `<div class="speed-rows">${table(
        [...(auto ? [t("实际模型")] : []), t("并发数"), t("总吞吐速度") + " (token/s)", t("观测时长") + " (s)"],
        throughput.map(row => [...(auto ? [esc(source(row))] : []), fmt(row.concurrency),
          fmt(row.aggregate_tokens_per_second), fmt(row.observed_seconds)])
      )}</div>` : `<p class="empty">${t("暂无可计算总吞吐速度的新样本。")}</p>`
    }</section>`;
    return aggregate + chart("tokens_per_second", "生成速度", "token/s", "speed-tps")
      + chart("ttft_ms", "首 Token 等待", "ms", "speed-ttft")
      + `<details class="speed-details"><summary>${t("逐次调用数据")} · ${points.length}</summary><div class="speed-rows">${table(
        [t("调用序号"), t("完成时间"), ...(auto ? [t("实际模型")] : []), t("输出 Token"), "token/s", t("首 Token 等待") + " (ms)"],
        points.map((p, index) => [index + 1, esc(time(p.time)), ...(auto ? [esc(source(p))] : []), fmt(p.output_tokens), fmt(p.tokens_per_second), fmt(p.ttft_ms)]).reverse()
      )}</div></details>`;
  },

  openModelKey(upstreamId, model) { options.manageKey?.(upstreamId, model); },
  openModelCall(qualified, upstreamId, placementId = "") {
    const model = this.state.models.find(m => m.qualified === qualified && m.upstream_id === upstreamId);
    if (!model) return;
    const upstream = this.state.upstreams.find(u => u.id === upstreamId);
    const deploymentAlias = model.execution_placement?.deployment_id;
    const pinned = Boolean(upstream && !model.virtual && model.kind !== "service" && !deploymentAlias);
    const placements=this.catalogPlacementsFor(model);
    const placement=placements.find(item=>item.deployment_id===placementId);
    if (placementId && !placement) {
      this.toast(VRouterI18n.t("所选执行节点暂不可用。"));
      return;
    }
    const voicePlacement = placement && upstreamId === "app-v-voice";
    $("modelCallPlacementField").hidden=upstreamId!=="app-image-studio" && !voicePlacement && !deploymentAlias;
    VRouterI18n.bind($("modelCallPlacementName"),"textContent",()=>deploymentAlias
      ? model.execution_placement.node_name || model.execution_placement.node_id
      : placement ? (voicePlacement ? placement.node_id : this.studioPlacementName(placement)) : VRouterI18n.t("主节点"));
    const bases = this.state.status?.base_urls || {};
    const base = (bases.internal || "http://v-scheduler:8080/v1").replace(/\/$/, "");
    const shell = value => "'" + String(value).replaceAll("'", "'\\''") + "'";
    const native = pinned ? model.id : model.qualified;
    const chat = [{role: "user", content: "Hello"}];
    const decision = [{name:"category",type:"choice",choices:[{value:"general",description:"General request"},{value:"technical",description:"Technical request"}],instructions:"Classify the request"}];
    const jsonBodies = {
      "/chat/completions": {messages: chat},
      "/messages": {messages: chat, max_tokens: 128},
      "/responses": {input:"Hello", store:false},
      "/completions": {prompt:"Hello", max_tokens:128},
      "/embeddings": {input:"Example text"},
      "/rerank": {query:"Example query", documents:["First document","Second document"], top_n:1},
      "/images/generations": {prompt:"A mountain at sunrise"},
      "/videos/generations": {prompt:"A mountain at sunrise"},
      "/audio/speech": {input:"Hello", voice:"alloy"},
      "/moderations": {input:"Example text"},
      "/systemone": {state:"Example request", questions:{general:{type:"noul",instructions:"Is the request general?"}}},
      "/decisions": {input:"Example request", questions:decision},
    };
    const multipart = {
      "/ocr": ["image=@image.png"],
      "/audio/transcriptions": ["file=@audio.wav"],
      "/audio/translations": ["file=@audio.wav"],
      "/images/edits": ["image=@image.png", "prompt=A watercolor painting"],
      "/images/variations": ["image=@image.png"],
    };
    const known = [...new Set([...Object.keys(jsonBodies), ...Object.keys(multipart)])];
    const declared = (model.endpoints || []).map(value => this.normalizeEndpoint(value));
    const methods = known.filter(path => {
      if (voicePlacement) return path === "/audio/transcriptions";
      if (placement && path !== "/images/generations") return false;
      if (deploymentAlias) return declared.includes(this.normalizeEndpoint(path));
      if (model.virtual) return path !== "/ml/predictions" && declared.includes(this.normalizeEndpoint(path));
      if (!upstream || !PG_ENDPOINTS.some(endpoint => endpoint.path === path)) {
        return declared.includes(this.normalizeEndpoint(path));
      }
      if (upstream.protocol === "anthropic" && path === "/chat/completions") {
        return this.upstreamSupportsEndpoint(upstream, model, "/messages");
      }
      if (!pinned && upstream.protocol === "openai" && path === "/messages") {
        return this.upstreamSupportsEndpoint(upstream, model, "/chat/completions");
      }
      return this.upstreamSupportsEndpoint(upstream, model, path);
    });
    const output = $("modelCallExamples");
    output.replaceChildren();
    for (const path of methods) {
      const headers = path === "/messages"
        ? ['-H "x-api-key: $ACCESS_TOKEN"', "-H 'anthropic-version: 2023-06-01'"]
        : ['-H "Authorization: Bearer $ACCESS_TOKEN"'];
      if (pinned && !voicePlacement) headers.push("-H " + shell("X-VRouter-Upstream: " + upstreamId));
      const data = voicePlacement
        ? ["file=@audio.wav", "deployment_id=" + placement.deployment_id,
           "executor_id=" + placement.executor_id].map(value => "-F " + shell(value))
        : multipart[path]
        ? ["model=" + native, ...multipart[path]].map(value => "-F " + shell(value))
        : ["-H 'Content-Type: application/json'", "-d " + shell(JSON.stringify({model:native,...(path === "/systemone" && upstream?.protocol === "openai_decisions"
          ? {state:"Example request",questions:{category:{type:"choice",instructions:"Classify the request",criteria:{general:"General request",technical:"Technical request"}}}}
          : jsonBodies[path]),...(placement ? {compute_deployment_id:placement.deployment_id} : {})}))];
      const url = voicePlacement ? window.location.origin + API + VOICE_API + "/compute/transcriptions" : base + path;
      const command = ["curl -fsS " + shell(url), ...headers, ...data].join(" \\\n  ");
      const section = document.createElement("section");
      const title = document.createElement("h4");
      title.textContent = voicePlacement ? "POST " + VOICE_API + "/compute/transcriptions" : "POST /v1" + path;
      const pre = document.createElement("pre");
      pre.textContent = command;
      const copy = document.createElement("button");
      copy.type = "button";
      copy.className = "btn";
      copy.textContent = VRouterI18n.t("复制");
      copy.onclick = () => this.copyText(command);
      section.append(title, pre, copy);
      output.append(section);
    }
    $("modelCallName").textContent = [model.name || qualified, upstream?.name || model.upstream_name].filter(Boolean).join(" · ");
    $("modelCallLAN").textContent = lanBaseURL(bases);
    $("modelCallDeclared").textContent = !methods.length ? (model.endpoints || []).join(" · ") : "";
    $("modelCallAuthHint").hidden=Boolean(placement);
    VRouterI18n.bind($("modelCallHint"), "textContent", () => VRouterI18n.t(placement
      ? "指定远端部署时，ACCESS_TOKEN 填写 VOS 用户 token。"
      : deploymentAlias
      ? "部署使用完整模型 ID，ACCESS_TOKEN 可填写 VOS 用户 token 或允许该部署的 V-Scheduler Key。"
      : pinned
      ? "示例已指定当前上游；ACCESS_TOKEN 可用 VOS token 或 V-Scheduler Key，模型使用上游原生 ID。"
      : "示例使用目录中的完整模型 ID，由网关选路。"));
    $("modelCallNoExample").hidden = methods.length > 0;
    if (!$("modelCallDialog").open) $("modelCallDialog").showModal();
  },

  budgetFor(model) {
    const budgets = this.state.budgets || [];
    const bound = budgets.find((budget) => budget.model_id === model.qualified && !budget.upstream_url);
    if (bound) return bound;
    const url = (model.upstream_url || "").replace(/\/+$/, "");
    if (!url) return null;
    return budgets.find((budget) => budget.upstream_url
      && budget.upstream_url.replace(/\/+$/, "") === url
      && budget.model_id === model.id) || null;
  },

  budgetCell(model, budget) {
    if (model.virtual) return `<span class="muted">Auto</span>`;
    if (model.upstream_direct) return `<span class="pill warn">${VRouterI18n.t("直接放行（上游）")}</span>`;
    if (model.direct) return `<span class="pill warn">${VRouterI18n.t("直接放行（模型）")}</span>`;
    if (model.kind === "service") return `<span class="muted">${VRouterI18n.t("服务直通")}</span>`;
    if (!budget) return `<span class="muted">${VRouterI18n.t("自动（默认）")}</span>`;
    if (budget.mode === "direct") return `<span class="pill warn">${VRouterI18n.t("直接放行")}</span>`;
    if (budget.mode === "automatic") return `<span class="muted">${VRouterI18n.t("自动（默认）")}</span>`;
    const r = budget.resources || {};
    const parts = [
      `${Number(r.cpu_millicores || 0)} mCPU`,
      `${Number(r.memory_mib || 0)} MiB`,
      r.gpu_slots ? `${r.gpu_slots} GPU` : "",
      r.gpu_memory_mib ? `${r.gpu_memory_mib} MiB ${VRouterI18n.t("显存")}` : "",
    ].filter(Boolean);
    return `<span class="pill kind">${VRouterI18n.t("手动")}</span><div class="hint mono">${esc(parts.join(" · "))}</div>`;
  },

  budgetSummary(resources) {
    const r = resources || {};
    return [
      `${Number(r.cpu_millicores || 0)} mCPU`,
      `${Number(r.memory_mib || 0)} MiB`,
      Number(r.gpu_slots || 0) ? `${Number(r.gpu_slots)} GPU` : "",
      Number(r.gpu_memory_mib || 0) ? `${Number(r.gpu_memory_mib)} MiB ${VRouterI18n.t("显存")}` : "",
    ].filter(Boolean).join(" · ");
  },

  openBudgetDialog(qualified, upstreamId) {
    const model = this.state.models.find((item) => item.qualified === qualified && (!upstreamId || item.upstream_id === upstreamId));
    if (!model) return;
    const budget = this.budgetFor(model);
    const generic = model.upstream_source !== "v-scheduler";
    const resources = budget?.resources || budget?.default_resources || {};
    const limits = budget?.limits || budget?.default_limits || {};
    this.budgetGeneric = generic ? { upstream_url: model.upstream_url } : null;
    this.budgetTarget = { qualified, upstreamId };
    const automatic = budget?.default_resources || budget?.resources || null;
    $("budgetDefault").textContent = automatic
      ? `${VRouterI18n.t("自动默认预算")}：${this.budgetSummary(automatic)}${budget?.capacity ? ` · ${VRouterI18n.t("节点容量")} ${this.budgetSummary(budget.capacity)}` : ""}`
      : VRouterI18n.t("该模型没有自动默认预算（由上游直接转发），请按实测结果填写。");
    $("budgetRestore").hidden = !budget || budget.mode === "automatic";
    $("budgetModel").value = generic ? model.id : qualified;
    $("budgetModelName").textContent = model.name || model.qualified;
    $("budgetMode").querySelector('option[value="direct"]').disabled = generic;
    $("budgetMode").value = budget?.mode === "direct" && !generic ? "direct" : "calibrated";
    $("budgetCpu").value = Number(resources.cpu_millicores || 0) || "";
    $("budgetMemory").value = Number(resources.memory_mib || 0) || "";
    $("budgetGpuSlots").value = Number(resources.gpu_slots || 0);
    $("budgetGpuMemory").value = Number(resources.gpu_memory_mib || 0);
    $("budgetMaxTokens").value = Number(limits.max_tokens || 0) || "";
    $("budgetNumCtx").value = Number(limits["options.num_ctx"] || 0) || "";
    $("budgetNumPredict").value = Number(limits["options.num_predict"] || 0) || "";
    $("budgetNumThread").value = Number(limits["options.num_thread"] || 0) || "";
    $("budgetNumBatch").value = Number(limits["options.num_batch"] || 0) || "";
    $("budgetNumGpu").value = Number(limits["options.num_gpu"] || 0);
    $("budgetConfirm").checked = false;
    $("budgetError").textContent = "";
    this.updateBudgetMode();
    $("budgetDialog").showModal();
  },

  updateBudgetMode() {
    const direct = $("budgetMode").value === "direct";
    $("budgetResources").hidden = direct;
    $("budgetLimits").hidden = direct || Boolean(this.budgetGeneric);
    $("budgetDirectNote").hidden = !direct;
  },

  async saveBudget(event) {
    event.preventDefault();
    const model = $("budgetModel").value;
    const mode = $("budgetMode").value;
    $("budgetError").textContent = "";
    if (!$("budgetConfirm").checked) {
      $("budgetError").textContent = VRouterI18n.t("请先确认已了解该修改的影响");
      return false;
    }
    try {
      let body;
      if (mode === "direct") {
        body = { model_id: model, mode: "direct" };
      } else {
        const resources = {
          cpu_millicores: Number($("budgetCpu").value),
          memory_mib: Number($("budgetMemory").value),
          gpu_slots: Number($("budgetGpuSlots").value || 0),
          gpu_memory_mib: Number($("budgetGpuMemory").value || 0),
        };
        if (!(resources.cpu_millicores > 0) || !(resources.memory_mib > 0)) {
          throw new Error(VRouterI18n.t("CPU 和内存预算必须大于 0"));
        }
        if (resources.gpu_memory_mib > 0 && !(resources.gpu_slots > 0)) {
          throw new Error(VRouterI18n.t("设置显存预算时必须设置 GPU 槽位"));
        }
        body = { model_id: model, mode: "calibrated", resources };
        if (this.budgetGeneric) {
          body.upstream_url = this.budgetGeneric.upstream_url;
        } else {
          const limits = {
            max_tokens: Number($("budgetMaxTokens").value),
            "options.num_ctx": Number($("budgetNumCtx").value),
            "options.num_predict": Number($("budgetNumPredict").value),
            "options.num_thread": Number($("budgetNumThread").value),
            "options.num_batch": Number($("budgetNumBatch").value),
            "options.num_gpu": Number($("budgetNumGpu").value || 0),
          };
          for (const [key, value] of Object.entries(limits)) {
            if (!Number.isInteger(value) || value < 0 || (key !== "options.num_gpu" && value === 0)) {
              throw new Error(VRouterI18n.t("运行上限必须是正数"));
            }
          }
          body.limits = limits;
        }
      }
      await this.api("POST", "/scheduler/api/v1/model-budgets/calibrate", body);
      $("budgetDialog").close();
      this.toast(mode === "direct" ? VRouterI18n.t("该模型已直接放行，不再参与调度准入") : VRouterI18n.t("模型预算已校准"));
      await this.refresh();
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      $("budgetError").textContent = userErrorMessage(err);
    }
    return false;
  },

  async setDeploymentDirect(modelId, direct) {
    try {
      await this.api("PUT", "/api/v1/model-routing", { model_id: modelId, direct });
      await this.refresh();
      this.toast(VRouterI18n.t(direct ? "该部署已直接放行" : "该部署已恢复调度准入"));
    } catch (err) {
      if (isSessionError(err)) { recordDiagnostic("AUTH_REQUEST_REJECTED", "gateway_request"); this.showError(""); return; }
      this.toast(VRouterI18n.t("操作失败：") + err.message);
    }
  },

  async setModelDirect(upstreamId, native, direct) {
    try {
      const saved = await this.api("PUT", "/api/v1/model-routing", { model_id: `${upstreamId}/${native}`, direct });
      for (const model of this.state.models.filter(item=>item.upstream_id===upstreamId&&item.id===native)) model.direct=saved.direct;
      this.renderModels();
      this.toast(direct ? VRouterI18n.t("该模型已直接放行，不再参与调度准入") : VRouterI18n.t("该模型已恢复调度准入"));
      await this.refresh();
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      this.toast(VRouterI18n.t("操作失败：") + err.message);
    }
  },

  async restoreBudget(qualified, upstreamId) {
    const model = this.state.models.find((item) => item.qualified === qualified && (!upstreamId || item.upstream_id === upstreamId));
    if (!model) return false;
    if (!confirm(`${VRouterI18n.t("恢复默认预算")} ${this.modelLabel(qualified, upstreamId)}?`)) return false;
    const generic = model.upstream_source !== "v-scheduler";
    try {
      await this.api("POST", "/scheduler/api/v1/model-budgets/restore", generic
        ? { model_id: model.id, upstream_url: model.upstream_url }
        : { model_id: qualified });
      this.toast(VRouterI18n.t("已恢复默认预算"));
      await this.refresh();
      return true;
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      this.toast(VRouterI18n.t("恢复失败：") + err.message);
      return false;
    }
  },

  async restoreBudgetFromDialog() {
    if (!this.budgetTarget) return;
    const restored = await this.restoreBudget(this.budgetTarget.qualified, this.budgetTarget.upstreamId);
    if (restored) $("budgetDialog").close();
  },

  domainChoices(target, values = ['general']) {
    const rows = (this.state.domainCatalog || []).map(d => [d.id, d.name]);
    setChoices($(target), rows.length ? rows : [['general', '通用']], values.length ? values : ['general']);
  },
  async addDomain(target) {
    const name = $(target + 'Name').value.trim();
    if (!name) return;
    try {
      const result = await this.api('POST', '/api/v1/model-domains', {name});
      const catalog = await this.api('GET', '/api/v1/model-domains');
      this.state.domainCatalog = catalog.domains;
      for (const field of ['ufDomains','regDomains','modelEditDomains','managedDomains']) {
        const values = readChoices($(field));
        if (field === target && !values.includes(result.domain.id)) values.push(result.domain.id);
        this.domainChoices(field, values);
      }
      $(target + 'Name').value = '';
      this.renderModels();
    } catch (error) { this.toast(userErrorMessage(error)); }
  },
  openModelDomains(qualified, upstreamId) {
    const model = this.state.models.find(m => m.qualified === qualified && m.upstream_id === upstreamId);
    if (!model) return;
    $('domainModel').value = qualified; $('domainUpstream').value = upstreamId;
    this.domainChoices('managedDomains', model.domains); $('domainError').textContent = '';
    $('modelDomainsDialog').showModal();
  },
  async saveModelDomains(event) {
    event.preventDefault();
    try {
      await this.api('PATCH','/api/v1/models',{model:$('domainModel').value,upstream_id:$('domainUpstream').value,domains:readChoices($('managedDomains'))});
      $('modelDomainsDialog').close(); await this.refresh();
    } catch (error) { $('domainError').textContent = userErrorMessage(error); }
    return false;
  },
  openModelDialog(qualified, upstreamId) {
    const model = this.state.models.find((item) => item.qualified === qualified && (!upstreamId || item.upstream_id === upstreamId));
    if (!model) return;
    this.domainChoices("modelEditDomains", model.domains);
    $("modelEditName").textContent = model.name || model.qualified;
    $("modelEditQualified").value = model.qualified;
    $("modelEditUpstream").value = model.upstream_id || "";
    const visibility = $("modelEditVisibility");
    visibility.value = model.visibility || "";
    visibility.dataset.original = visibility.value;
    const deployment = Array.isArray(model.supported_capabilities);
    visibility.disabled = deployment || model.upstream_source === "registered" || model.visibility_manageable === false;
    $("modelEditKind").value = ["chat", "embedding", "unknown"].includes(model.kind) ? model.kind : "";
    const protocol = this.state.upstreams.find(u => u.id === model.upstream_id)?.protocol || 'openai';
    const metadata = effectiveMetadata(model, protocol);
    const capabilities = deployment
      ? model.supported_capabilities.map(id => CAPABILITIES.find(([cap]) => cap === id) || [id, id])
      : CAPABILITIES;
    setChoices($("modelEditCapabilities"), capabilities, deployment ? model.capabilities : metadata.capabilities);
    setChoices($("modelEditEndpoints"), deployment ? model.supported_endpoints.map(id => [id, id]) : ENDPOINTS, metadata.endpoints);
    if (deployment && model.supported_endpoints.length === 1 && model.supported_endpoints[0] === "ocr") {
      $("modelEditCapabilities").querySelectorAll("input").forEach(input => {
        if (input.value === "ocr") input.disabled = true;
      });
    }
    $("modelEditEndpoints").querySelectorAll("input").forEach(input => {input.disabled = deployment;});
    $("modelEditKind").disabled = deployment;
    this.modelEditMetadataBaseline = JSON.stringify([$("modelEditKind").value, readChoices($("modelEditCapabilities")), readChoices($("modelEditEndpoints"))]);
    const reasoning = $("modelEditReasoning");
    reasoning.value = model.reasoning_control ? JSON.stringify(model.reasoning_control, null, 2) : "";
    reasoning.dataset.original = reasoning.value;
    reasoning.disabled = deployment;
    $("modelEditError").textContent = "";
    $("modelDialog").showModal();
  },

  async saveModelMetadata(event) {
    event.preventDefault();
    $("modelEditError").textContent = "";
    try {
      const payload = {
        model: $("modelEditQualified").value,
        upstream_id: $("modelEditUpstream").value,
        domains: readChoices($("modelEditDomains")),
      };
      const visibility = $("modelEditVisibility");
      if (!visibility.disabled && visibility.value !== visibility.dataset.original) payload.visibility = visibility.value || null;
      const kind = $("modelEditKind").value;
      const capabilities = readChoices($("modelEditCapabilities")), endpoints = readChoices($("modelEditEndpoints"));
      if (JSON.stringify([kind, capabilities, endpoints]) !== this.modelEditMetadataBaseline) {
        payload.capabilities = capabilities;
        if (!$("modelEditKind").disabled) {payload.endpoints = endpoints; if (kind) payload.kind = kind;}
      }
      const reasoning = $("modelEditReasoning");
      if (reasoning.value !== reasoning.dataset.original) {
        const raw = reasoning.value.trim();
        payload.reasoning_control = raw ? JSON.parse(raw) : null;
      }
      await this.api("PATCH", "/api/v1/models", payload);
      $("modelDialog").close();
      this.toast(VRouterI18n.t("模型元数据已保存"));
      await this.refresh();
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      $("modelEditError").textContent = userErrorMessage(err);
    }
    return false;
  },

  async rediscoverModelMetadata() {
    $("modelEditError").textContent = '';
    try {
      const upstream = $("modelEditUpstream").value;
      await this.api('PATCH', '/api/v1/models', {model: $("modelEditQualified").value, upstream_id: upstream, metadata_override: false});
      if (this.state.upstreams.find(item => item.id === upstream)?.source === "api") {
        await this.api('POST', '/api/v1/upstreams/' + encodeURIComponent(upstream) + '/refresh');
      }
      $("modelDialog").close();
      await this.refresh();
      this.toast(VRouterI18n.t('已重新识别上游能力'));
    } catch (error) { $("modelEditError").textContent = error.message; }
  },

  renderUpstreams() {
    const ups = this.state.upstreams;
    VRouterI18n.bind($("upstreamsTable"), "innerHTML", () => ups.length
      ? table(
          [VRouterI18n.t("名称"), VRouterI18n.t("类型"), VRouterI18n.t("来源"), VRouterI18n.t("模型"), VRouterI18n.t("状态"), VRouterI18n.t("操作")],
          ups.map((u) => {
            const manual = u.source === "api";
            const registered = u.source === "registered";
            const editable = u.manageable !== false;
            const scope = (u.owner || u.visibility === "private")
              ? ` · ${u.visibility === "private" ? "Private" : "Shared"}${u.owner ? ` · owner ${esc(u.owner)}` : ""}`
              : (registered ? " · Public" : "");
            return [
              `<span class="mono" title="${esc(u.base_url)}">${esc(u.name)}</span><div class="hint mono">ID: ${esc(u.id)} · ${esc(u.protocol || (u.source === "model-hub" ? "chat_completions" : "openai"))}${u.base_url ? ` · ${esc(u.base_url)}` : ""}${scope}</div><div class="hint">${u.routing?.direct ? `${VRouterI18n.t("进行中")} ${u.inflight || 0} · ${VRouterI18n.t("直接放行")}` : `${VRouterI18n.t("进行中")} ${u.inflight || 0} / ${u.routing?.max_inflight || VRouterI18n.t("不限")} · ${VRouterI18n.t("权重")} ${u.routing?.weight || 1}`}${u.routing?.disabled ? VRouterI18n.t(" · 已暂停") : ""}</div>`,
              `<span class="pill ${u.kind}">${kindLabel(u.kind)}</span>`,
              u.source === "api" ? (u.kind === "cloud" ? VRouterI18n.t("云端 API") : VRouterI18n.t("手动添加")) : u.source === "registered" ? VRouterI18n.t("后端注册") : u.source === "video-structure" ? VRouterI18n.t("视频结构化") : u.source === "v-scheduler" ? "V-Scheduler" : "Model Hub",
              u.models,
              this.upstreamStatusPill(u),
              (editable
                ? `<button class="btn" onclick="app.openRouting('${esc(u.id)}')">${VRouterI18n.t("调度")}</button>`
                : `<span class="muted" style="font-size:12px">${VRouterI18n.t("仅")} owner/${VRouterI18n.t("管理员可操作")}</span>`) + (manual && editable
                ? `<div class="actions">` +
                  `<button class="btn" onclick="app.openUpstreamDialog('${esc(u.id)}')">${VRouterI18n.t("编辑")}</button>` +
                  `<button class="btn" onclick="app.refreshUpstream('${esc(u.id)}')">${VRouterI18n.t("刷新")}</button>` +
                  `<button class="btn danger" onclick="app.deleteUpstream('${esc(u.id)}', '${esc(u.name)}')">${VRouterI18n.t("删除")}</button></div>`
                : registered && editable
                  ? `<div class="actions"><button class="btn danger" onclick="app.unregisterService('${esc(u.id)}', '${esc(u.name)}')">${VRouterI18n.t("注销")}</button></div><span class="muted" style="font-size:12px">${VRouterI18n.t("服务心跳注册")}${u.routing?.direct ? ` · ${VRouterI18n.t("直接放行")}` : ""}</span>`
                  : registered
                    ? `<span class="muted" style="font-size:12px">${VRouterI18n.t("服务心跳注册")}${u.routing?.direct ? ` · ${VRouterI18n.t("直接放行")}` : ""}</span>`
                  : u.source === "video-structure"
                    ? `<span class="muted" style="font-size:12px">${VRouterI18n.t("自动发现")} · ${VRouterI18n.t("只读")}</span>`
                    : u.source === "v-scheduler"
                      ? `<span class="muted" style="font-size:12px">V-Scheduler · ${VRouterI18n.t("内置后端")}</span>`
                      : `<span class="muted" style="font-size:12px">${VRouterI18n.t("由")} Model Hub ${VRouterI18n.t("自动管理")}</span>`),
            ];
          }),
          [false, false, false, true, false, false],
        )
      : `<div class="empty">${VRouterI18n.t("暂无上游")}</div>`);
  },

  upstreamStatusPill(u) {
    if (u.virtual) return `<span class="pill kind">${VRouterI18n.t('内置路由')}</span>`;
    const state = (u.status && u.status.state) || (u.healthy ? "healthy" : "discovery_failed");
    const meta = {
      healthy: [VRouterI18n.t(u.protocol === "pi" || u.provider ? "目录就绪" : "健康"), "ok"],
      paused: [VRouterI18n.t("已暂停"), "warn"],
      lease_expired: [VRouterI18n.t("心跳中断"), "bad"],
      circuit_open: [VRouterI18n.t("熔断中"), "bad"],
      discovery_failed: [VRouterI18n.t("发现失败"), "bad"],
      auth_failed: [VRouterI18n.t("鉴权失败"), "bad"],
      no_models: [VRouterI18n.t("无模型"), "warn"],
      full: [VRouterI18n.t("满载"), "warn"],
    }[state] || [VRouterI18n.t("异常"), "bad"];
    const title = (u.status && u.status.detail) || u.last_error || meta[0];
    const until = state === "circuit_open" && u.status && u.status.circuit_open_until ? ` · ${new Date(u.status.circuit_open_until).toLocaleTimeString()} ${VRouterI18n.t("恢复")}` : "";
    return `<span class="pill ${meta[1]}" title="${esc(title)}">${meta[0]}${until}</span>`;
  },

  renderPlaygroundOptions() {
    const previous = $("pgModel").value;
    const usable = this.state.models
      .filter((m) => !m.short && m.kind !== "service" && this.playgroundEndpointsForModel(m).length)
      .sort((a, b) => this.playgroundModelRank(a.qualified) - this.playgroundModelRank(b.qualified) || a.qualified.localeCompare(b.qualified));
    VRouterI18n.bind($("pgModel"), "innerHTML", () => usable.map(m => `<option value="${esc(m.qualified)}">${esc(m.name || m.qualified)}${m.execution_placement ? ` · ${esc(m.execution_placement.node_id)}` : ""}</option>`).join("") || `<option value="">（${VRouterI18n.t("无可用模型")}）</option>`);
    if ([...$("pgModel").options].some(o => o.value === previous)) $("pgModel").value = previous;
    this.renderPlaygroundEndpoints();
  },
  renderPlaygroundEndpoints() {
    const previous = $("pgEndpoint").value;
    const endpoints = this.playgroundEndpointsForValue($("pgModel").value);
    VRouterI18n.bind($("pgEndpoint"), "innerHTML", () => endpoints.map(e => `<option value="${esc(e.id)}">${esc(e.label)}</option>`).join("") || `<option value="">（${VRouterI18n.t("无可用接口")}）</option>`);
    if (endpoints.some(e => e.id === previous)) $("pgEndpoint").value = previous;
    this.renderPlaygroundUpstreams();
    this.updatePlaygroundMode();
  },
  renderPlaygroundUpstreams() {
    const value = $("pgModel").value, endpoint = this.playgroundEndpoint();
    const previous = this.pgPlacementTarget?.upstream || $("pgUpstream").value;
    const candidates = this.playgroundCandidates(value, endpoint);
    VRouterI18n.bind($("pgUpstream"), "innerHTML", () => candidates.map(u => `<option value="${esc(u.id)}">${esc(u.name)} · ${esc(u.id)}</option>`).join("") || `<option value="">${VRouterI18n.t("无可用上游")}</option>`);
    if (candidates.some(u => u.id === previous)) $("pgUpstream").value = previous;
    this.renderPlaygroundPlacement();
  },
  updatePlaygroundMode() {
    const endpoint = this.playgroundEndpoint();
    const isEmbedding = endpoint?.id === "embeddings";
    $("pgStream").disabled = !endpoint?.stream;
    $("pgStream").checked = !!endpoint?.stream && $("pgStream").checked;
    VRouterI18n.bind($("pgInput"), "placeholder", () => endpoint?.id === 'decisions' ? '{"input":"A billing issue","questions":[{"name":"billing","type":"predicate","instructions":"Is this about billing?"}]}' : endpoint?.id === 'systemone' ? '{"state":"A billing issue", "questions":{"billing":{"type":"noul","instructions":"Is this about billing?"}}}' : isEmbedding ? VRouterI18n.t("输入要向量化的文本，Enter 发送") : VRouterI18n.t("输入消息，Enter 发送，Shift+Enter 换行"));
  },
  playgroundModelRank(value) {
    const endpoints = this.playgroundEndpointsForValue(value);
    if (endpoints.some(e => ["chat", "responses", "messages", "completions"].includes(e.id))) return 0;
    if (endpoints.some(e => e.id === "embeddings")) return 1;
    return 2;
  },
  playgroundEndpoint() {
    return PG_ENDPOINTS.find(e => e.id === $("pgEndpoint").value) || null;
  },
  playgroundEndpointsForValue(value) {
    const target=this.pgPlacementTarget;
    if (!target || value!==target.qualified) return PG_ENDPOINTS.filter(e => this.playgroundCandidates(value, e).length);
    return PG_ENDPOINTS.filter(e => (!target.id || e.id==="images")
      && this.playgroundCandidates(value, e).some(upstream=>upstream.id===target.upstream));
  },
  playgroundEndpointsForModel(model) {
    return PG_ENDPOINTS.filter(e => this.playgroundCandidates(model.qualified, e).length);
  },
  playgroundCandidates(value, endpoint) {
    if (!value || !endpoint) return [];
    const rows = this.state.models.filter(m => !m.short && m.qualified === value);
    if (rows.some(m => m.virtual)) return rows.some(m => m.endpoints?.some(value=>this.normalizeEndpoint(value)===this.normalizeEndpoint(endpoint.path))) ? [{id:'auto',name:'Auto'}] : [];
    const seen = new Set();
    const out = [];
    for (const row of rows) {
      const native = row.id || value;
      for (const u of this.state.upstreams) {
        if (seen.has(u.id) || u.routing?.disabled || !u.model_ids?.includes(native)) continue;
        if (this.upstreamSupportsEndpoint(u, row, endpoint.path)) {
          seen.add(u.id);
          out.push(u);
        }
      }
    }
    return out;
  },
  upstreamSupportsEndpoint(u, model, path) {
    if (path === '/decisions' || u.protocol === 'openai_decisions') {
      return u.protocol === 'openai_decisions' && ['/decisions', '/systemone'].includes(path);
    }
    if (u.protocol === 'typesafe' && path !== '/systemone') return false;
    const source = u.source || (u.kind === "local" ? "model-hub" : "");
    if (["model-hub", "v-scheduler"].includes(source)) {
      const role = (u.role || "").toLowerCase();
      if (role === "rerank" && path !== "/rerank") return false;
      if (path === "/rerank" && ["generate", "embed", "embedding"].includes(role)) return false;
    }
    const chatOnly = ["chat_completions", "ollama", "pi"].includes(u.protocol) || (!u.protocol && source === "model-hub");
    if (path === "/messages") {
      if (!chatOnly && u.protocol !== "anthropic") return false;
    } else if (u.protocol === "anthropic") {
      return false;
    }
    const endpoints = (model.endpoints || []).map(e => this.normalizeEndpoint(e));
    if (endpoints.length) {
      const wanted = this.normalizeEndpoint(path);
      if (endpoints.includes(wanted)) return true;
      if (endpoints.includes("chat_completions") && path === "/chat/completions") return true;
      if (endpoints.includes("chat_completions") && chatOnly && ["/responses", "/messages"].includes(path)) return true;
      return false;
    }
    const role = (u.role || "").toLowerCase();
    const knownCaps = this.modelHasKnownCapability(model);
    if (["/chat/completions", "/responses", "/messages", "/completions"].includes(path)) {
      if (["model-hub", "v-scheduler"].includes(source) && ["embed", "embedding"].includes(role)) return false;
      if (knownCaps) return this.modelHasAnyCapability(model, ["chat", "completion", "completions", "generate", "generation", "tools", "thinking"]);
      return model.kind !== "embedding";
    }
    if (path === "/embeddings") {
      if (["model-hub", "v-scheduler"].includes(source) && role === "generate") return false;
      if (knownCaps) return this.modelHasAnyCapability(model, ["embedding", "embeddings"]);
      return model.kind !== "chat";
    }
    return !chatOnly;
  },
  normalizeEndpoint(endpoint) {
    const e = String(endpoint || "").trim().toLowerCase().replace(/^\/v1\//, "").replace(/^\//, "").replaceAll("-", "_").replaceAll("/", "_");
    if (["chat", "chat_completions", "chat_completions"].includes(e)) return "chat_completions";
    if (["response", "responses"].includes(e)) return "responses";
    if (["message", "messages", "anthropic_messages"].includes(e)) return "messages";
    if (["completion", "completions"].includes(e)) return "completions";
    if (["embedding", "embeddings"].includes(e)) return "embeddings";
    return e.replaceAll("_", "/");
  },
  modelHasKnownCapability(model) {
    return (model.capabilities || []).some(c => ["embedding", "embeddings", "chat", "completion", "completions", "generate", "generation", "tools", "thinking", "image", "images", "image_generation", "image_edit", "image_variation", "video", "videos", "video_generation", "asr", "tts", "speech", "translation", "moderation", "rerank"].includes(String(c).trim().toLowerCase()));
  },
  modelHasAnyCapability(model, names) {
    const wanted = new Set(names);
    return (model.capabilities || []).some(c => wanted.has(String(c).trim().toLowerCase()));
  },
  openRouting(id) {
    const u = this.state.upstreams.find(u => u.id === id);
    if (!u) return;
    $("routingId").value = id; $("routingWeight").value = u.routing?.weight || 1;
    $("routingMax").value = u.routing?.max_inflight || 0; $("routingDisabled").checked = !!u.routing?.disabled;
    $("routingDirect").checked = !!u.routing?.direct;
    const managed = u.source !== "api";
    $("routingDirect").disabled = managed && this.state.status?.is_admin !== true;
    VRouterI18n.bind($("routingDirectHint"), "textContent", () => managed
      ? VRouterI18n.t("该上游由 V-Scheduler 或应用托管；直接放行会让其下所有模型跳过模型预算与调度准入，仅管理员可设置。")
      : VRouterI18n.t("直接放行会跳过并发上限、熔断、模型预算与调度准入，并在有多个可用上游时优先选择；暂停仍然生效。外部云端 API 通常应直接放行。"));
    $("routingError").textContent = ""; this.updateRoutingDirect(); $("routingDialog").showModal();
  },
  updateRoutingDirect() {
    const direct = $("routingDirect").checked;
    $("routingWeight").disabled = direct; $("routingMax").disabled = direct;
  },
  async saveRouting(e) {
    e.preventDefault();
    try {
      await this.api("PUT", "/api/v1/upstreams/" + encodeURIComponent($("routingId").value) + "/routing", {
        weight: Number($("routingWeight").value), max_inflight: Number($("routingMax").value), disabled: $("routingDisabled").checked, direct: $("routingDirect").checked
      });
      $("routingDialog").close(); await this.refresh(); this.toast(VRouterI18n.t("调度配置已保存"));
    } catch(err) {if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;} $("routingError").textContent = userErrorMessage(err); }
    return false;
  },

  // ---------- about ----------
  openAbout() {
    const st = this.state.status;
    VRouterI18n.bind($("aboutBody"), "innerHTML", () => [
      [VRouterI18n.t("版本"), st?.version ? "v" + st.version : VRouterI18n.t("未知")],
      [VRouterI18n.t("应用 ID"), "com.ictrek.v-router"],
      [VRouterI18n.t("VOS 内调用"), "http://v-scheduler:8080/v1"],
      [VRouterI18n.t("局域网调用"), "http://<vos-host>:22888/v1"],
      [VRouterI18n.t("API 文档"), VRouterI18n.t("本页面「API 文档」页签，由网关实时生成")],
      [VRouterI18n.t("项目仓库"), "github.com/ictrektech/V-Scheduler"],
    ].map(([k, v]) => `<div class="about-row"><span class="k">${k}</span><span class="v">${esc(v)}</span></div>`).join(""));
    $("aboutDialog").showModal();
  },


  // ---------- registration dialog ----------
  openRegistrationDialog() {
    $("registrationForm").reset();
    this.domainChoices("regDomains");
    $("regProviderNote").hidden=true;
    $("regProtocol").value = "openai";
    $("regAuthField").hidden = true;
    $("regVisibility").value = "public";
    $("regMode").value = "api";
    $("regCapabilityPreset").value = "chat";
    $("regTTL").value = "90";
    $("regPreset").value = "";
    $("regScheduler").value = "scheduled";
    $("regSchedulerField").hidden = !this.state.status?.is_admin;
    $("regError").textContent = "";
    this.renderRegistrationResult(null);
    this.setRegistrationModelChoices([]);
    this.applyRegistrationPreset();
    this.updateRegistrationMode();
    $("registrationDialog").showModal();
  },
  updateRegistrationMode() {
    const paddleOcr = $("regProtocol").value === "paddleocr";
    if (paddleOcr) $("regMode").value = "single";
    $("regMode").disabled = paddleOcr;
    const single = $("regMode").value === "single";
    $("regSingleFields").hidden = !single;
    if (single && !readChoices($("regEndpoints")).length) this.applyRegistrationPreset();
  },
  updateRegistrationProtocol() {
    $("regAuthField").hidden = $("regProtocol").value !== "anthropic";
    if ($("regProtocol").value === "paddleocr") {
      $("regCapabilityPreset").value = "ocr";
      this.applyRegistrationPreset();
    } else if (["typesafe", "openai_decisions"].includes($("regProtocol").value)) {
      $("regCapabilityPreset").value = "decision";
      this.applyRegistrationPreset();
    } else if ($("regProtocol").value === "offline_asr") {
      $("regMode").value = "single";
      $("regCapabilityPreset").value = "asr";
      this.applyRegistrationPreset();
    } else if ($("regProtocol").value === "image_studio") {
      if (!["image_generation", "image_edit", "video_generation", "custom"].includes($("regCapabilityPreset").value)) {
        $("regCapabilityPreset").value = "image_generation";
        this.applyRegistrationPreset();
      }
    } else if (["asr", "ocr"].includes($("regCapabilityPreset").value)) {
      $("regCapabilityPreset").value = "chat";
      this.applyRegistrationPreset();
    }
    this.updateRegistrationMode();
  },
  applyRegistrationPreset() {
    const preset = $("regCapabilityPreset").value;
    if (preset === "custom") return;
    const presets = {
      chat: { endpoints: "chat_completions", caps: "chat, completion", kind: "chat" },
      chat_completions: { endpoints: "chat_completions", caps: "chat, completion", kind: "chat" },
      responses: { endpoints: "responses", caps: "completion, tools", kind: "chat" },
      messages: { endpoints: "messages", caps: "chat, completion", kind: "chat" },
      completions: { endpoints: "completions", caps: "completion", kind: "chat" },
      embedding: { endpoints: "embeddings", caps: "embedding", kind: "embedding" },
      rerank: { endpoints: "rerank", caps: "rerank", kind: "unknown" },
      image_generation: { endpoints: "images/generations", caps: "image_generation", kind: "unknown" },
      image_edit: { endpoints: "images/edits", caps: "image_edit", kind: "unknown" },
      image_variation: { endpoints: "images/variations", caps: "image_variation", kind: "unknown" },
      video_generation: { endpoints: "videos/generations", caps: "video_generation", kind: "unknown" },
      asr: { endpoints: "audio/transcriptions", caps: "asr", kind: "unknown" },
      ocr: { endpoints: "ocr", caps: "ocr, vision", kind: "unknown" },
      audio_translation: { endpoints: "audio/translations", caps: "translation", kind: "unknown" },
      tts: { endpoints: "audio/speech", caps: "tts", kind: "unknown" },
      moderation: { endpoints: "moderations", caps: "moderation", kind: "unknown" },
      decision: { endpoints: $("regProtocol").value === "openai_decisions" ? "systemone,decisions" : "systemone", caps: "decision", kind: "unknown" },
    };
    const p = presets[preset] || presets.chat;
    setChoices($("regEndpoints"), ENDPOINTS, splitList(p.endpoints));
    setChoices($("regCapabilities"), CAPABILITIES, splitList(p.caps));
    $("regModelKind").value = p.kind;
  },
  setRegistrationModelChoices(models) {
    const field = $("regModelPickField");
    const sel = $("regModelPick");
    VRouterI18n.bind(sel, "innerHTML", () => VRouterI18n.t('<option value="">选择一个模型转为单模型注册…</option>') + (models || []).map(m => `<option value="${esc(m)}">${esc(m)}</option>`).join(""));
    field.hidden = !(models && models.length);
  },
  pickRegistrationModel() {
    const model = $("regModelPick").value;
    if (!model) return;
    $("regModel").value = model;
    $("regMode").value = "single";
    if ($("regProtocol").value === "offline_asr") $("regCapabilityPreset").value = "asr";
    if ($("regProtocol").value === "image_studio" && !["image_generation", "image_edit", "video_generation", "custom"].includes($("regCapabilityPreset").value)) $("regCapabilityPreset").value = "image_generation";
    this.applyRegistrationPreset();
    this.updateRegistrationMode();
  },
  listFromInput(id) {
    return $(id).matches('.metadata-choices') ? readChoices($(id)) : splitList($(id).value);
  },
  registrationPayload() {
    validateProviderAddress($("regBaseURL").value);
    const p = {
      domains: readChoices($("regDomains")),
      service_id: $("regServiceId").value.trim(),
      name: $("regName").value.trim(),
      visibility: $("regVisibility").value,
      protocol: $("regProtocol").value,
      base_url: $("regBaseURL").value.trim(),
      api_key: $("regAPIKey").value,
      heartbeat_timeout_seconds: Number($("regTTL").value || 90),
    };
    if (p.protocol === "anthropic") p.auth_mode = $("regAuthMode").value;
    if (this.state.status?.is_admin && $("regScheduler").value === "direct") {
      p.scheduler = { mode: "direct" };
    }
    if ($("regMode").value === "single") {
      p.model = $("regModel").value.trim();
      p.endpoints = this.listFromInput("regEndpoints");
      p.capabilities = this.listFromInput("regCapabilities");
      p.model_kind = $("regModelKind").value || "unknown";
    }
    return p;
  },
  async testRegistration() {
    this.renderRegistrationResult({ pending: true });
    $("regError").textContent = "";
    const p = this.registrationPayload();
    try {
      if ($("regMode").value === "single") {
        if (!p.model || !p.endpoints?.length) throw new Error(VRouterI18n.t("单模型注册测试需要填写模型 ID 和支持接口"));
        this.renderRegistrationResult({ ok: true, protocol: p.protocol, models: [p.model], note: VRouterI18n.t("单模型声明完整；保存后会按 endpoints 过滤可访问接口。") });
        return;
      }
      const result = await this.api("POST", "/api/v1/upstreams/probe", { name: p.name || p.service_id || "registration", base_url: p.base_url, api_key: p.api_key, protocol: p.protocol, auth_mode: p.auth_mode, kind: "manual" });
      this.setRegistrationModelChoices(result.ok ? result.models || [] : []);
      this.renderRegistrationResult(result);
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      this.setRegistrationModelChoices([]);
      this.renderRegistrationResult({ ok: false, error: err.message });
    }
  },
  renderRegistrationResult(result) {
    const el = $("regProbeResult");
    if (!result) { el.hidden = true; el.className = "probe-result"; el.innerHTML = ""; return; }
    el.hidden = false;
    if (result.pending) { el.className = "probe-result"; VRouterI18n.bind(el, "textContent", () => VRouterI18n.t("正在测试…")); return; }
    if (result.protocol === "paddleocr" && result.ok) {
      el.className = "probe-result ok";
      VRouterI18n.bind(el, "textContent", () => VRouterI18n.t("配置有效。用 OCR API 上传图片，验证后端连通和识别结果。"));
      return;
    }
    el.className = "probe-result " + (result.ok ? "ok" : "bad");
    const models = result.models || [];
    VRouterI18n.bind(el, "innerHTML", () => (result.ok
      ? `<strong>${VRouterI18n.t("测试通过")}</strong><div class="hint">${esc(result.note || (models.length ? `${VRouterI18n.t("发现")} ${models.length} ${VRouterI18n.t("个模型")}：${models.slice(0, 12).map(esc).join(", ")}${models.length > 12 ? " …" : ""}` : VRouterI18n.t("模型列表为空")))}</div><div class="hint">${VRouterI18n.t("注册整个")} API ${VRouterI18n.t("时模型默认按上游协议可用")}；${VRouterI18n.t("也可以在下拉里选择一个模型")}，${VRouterI18n.t("再按该模型的真实能力注册单模型")}。</div>`
      : `<strong>${VRouterI18n.t("测试未通过")}</strong><div class="hint">${esc(result.error || VRouterI18n.t("未知错误"))}</div><div class="hint">${VRouterI18n.t("仍可保存单模型声明")}；${VRouterI18n.t("模型")} API ${VRouterI18n.t("模式需要")} /models ${VRouterI18n.t("可访问")}。</div>`) + (result.protocol === "anthropic" ? `<div class="hint">${esc(this.upstreamAuthStatus(result))}</div>` : ""));
  },
  async submitRegistration(event) {
    event.preventDefault();
    $("regSubmit").disabled = true;
    $("regError").textContent = "";
    try {
      const result = await this.api("POST", "/api/v1/registrations", this.registrationPayload());
      $("registrationDialog").close();
      this.toast(`${VRouterI18n.t("已注册")} ${result.upstream?.id || VRouterI18n.t("模型服务")}`);
      await this.refresh();
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      $("regError").textContent = userErrorMessage(err);
    } finally {
      $("regSubmit").disabled = false;
    }
    return false;
  },
  async unregisterService(id, name) {
    if (!confirm(`${VRouterI18n.t("注销注册服务")}「${name}」？${VRouterI18n.t("它的模型会立即退出新请求分配")}。`)) return;
    try {
      await this.api("DELETE", `/api/v1/registrations/${encodeURIComponent(id)}`);
      this.toast(VRouterI18n.t("已注销"));
      await this.refresh();
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      this.toast(VRouterI18n.t("注销失败：") + err.message);
    }
  },

  // ---------- upstream dialog ----------
  openCloudDialog() {
    this.openUpstreamDialog(null, "cloud");
  },

  clearNewUpstreamFields() {
    for (const id of ["ufName", "ufBaseURL", "ufAPIKey", "ufTestModel", "ufAsyncModel", "ufAsyncCreatePath", "ufAsyncQueryPath", "ufAsyncTaskIDPath", "ufAsyncStatusPath", "ufAsyncResultPath", "ufAsyncResultJSONPath", "ufAsyncInputPath", "ufAsyncSuccessStates", "ufAsyncFailureStates", "ufAsyncDefaultInput"]) {
      const el = $(id);
      el.value = "";
      el.defaultValue = "";
    }
  },

  setUpstreamModels(models, { loaded = true, preserve = false } = {}) {
    // Keep selected rows and any metadata the user already edited across probes.
    const previous = preserve ? this.readModelRows() : new Map();
    const selectedBefore = preserve ? new Set(this.upstreamModelSelection()) : null;
    const allSelected = selectedBefore && this.modelChoices.length && selectedBefore.size === this.modelChoices.length;
    this.modelChoices = [];
    const seen = new Set();
    for (const raw of models || []) {
      const model = typeof raw === "string" ? { id: raw } : raw;
      if (!model || !model.id || seen.has(model.id)) continue;
      seen.add(model.id);
      const prior = previous.get(model.id);
      const kind = model.kind === "unknown" ? "" : model.kind || "";
      this.modelChoices.push(effectiveMetadata({
        id: model.id,
        kind: prior ? prior.kind : kind,
        capabilities: prior ? prior.capabilities : (model.capabilities || []),
        endpoints: prior ? prior.endpoints : (model.endpoints || []),
      }, $("ufProtocol").value));
      this.modelChoices[this.modelChoices.length - 1].id = model.id;
      this.modelChoices[this.modelChoices.length - 1].metadata_override = prior ? prior.metadata_override : model.metadata_override === true;
    }
    this.modelChoicesLoaded = loaded;
    const selected = selectedBefore && !allSelected ? new Set([...selectedBefore].filter((id) => seen.has(id))) : seen;
    $("ufModels").innerHTML = this.modelChoices.map((model) => `<div class="model-choice" data-model="${esc(model.id)}">
      <label class="check"><input data-model-select type="checkbox" value="${esc(model.id)}" ${selected.has(model.id) ? "checked" : ""} onchange="app.updateUpstreamModelsHint()" /><span class="mono">${esc(model.id)}</span></label>
      <div class="model-meta">
        <select class="uf-model-kind" title="${esc(VRouterI18n.t("模型类型"))}">${modelKindOptions(model.kind)}</select>
        <details><summary>${esc(VRouterI18n.t("模型能力"))}</summary><div class="uf-model-caps metadata-choices">${choiceMarkup(CAPABILITIES, model.capabilities)}</div></details>
        <details><summary>${esc(VRouterI18n.t("支持接口"))}</summary><div class="uf-model-endpoints metadata-choices">${choiceMarkup(ENDPOINTS, model.endpoints)}</div></details>
      </div>
    </div>`).join("");
    $("ufModelsField").hidden = this.singleModelAddition || $("ufProtocol").value === "async_task" || !this.modelChoices.length;
    this.updateUpstreamModelsHint();
  },
  readModelRows() {
    const rows = new Map();
    for (const row of $("ufModels").querySelectorAll(".model-choice")) {
      const metadata = {
        kind: row.querySelector(".uf-model-kind")?.value || "",
        capabilities: readChoices(row.querySelector(".uf-model-caps")),
        endpoints: readChoices(row.querySelector(".uf-model-endpoints")),
      };
      const original = this.modelChoices.find(model => model.id === row.dataset.model);
      const sorted = values => JSON.stringify([...(values || [])].sort());
      metadata.metadata_override = original?.metadata_override === true || metadata.kind !== original?.kind || sorted(metadata.capabilities) !== sorted(original?.capabilities) || sorted(metadata.endpoints) !== sorted(original?.endpoints);
      rows.set(row.dataset.model, metadata);
    }
    return rows;
  },
  upstreamModelSelection() {
    return [...$("ufModels").querySelectorAll('input[data-model-select]:checked')].map((el) => el.value);
  },
  upstreamModelPayload() {
    const rows = this.readModelRows();
    return this.upstreamModelSelection().map((id) => {
      const row = rows.get(id) || {};
      const item = { id };
      if (row.kind) item.kind = row.kind;
      if (row.capabilities?.length) item.capabilities = row.capabilities;
      if (row.endpoints?.length) item.endpoints = row.endpoints;
      item.metadata_override = row.metadata_override === true;
      return item;
    });
  },
  selectAllUpstreamModels(on) {
    for (const el of $("ufModels").querySelectorAll('input[data-model-select]')) el.checked = on;
    this.updateUpstreamModelsHint();
  },
  updateUpstreamModelsHint() {
    const selected = this.upstreamModelSelection().length;
    VRouterI18n.bind($("ufModelsHint"), "textContent", () => `${VRouterI18n.t("已选择")} ${selected} / ${this.modelChoices.length} ${VRouterI18n.t("个模型")}；${VRouterI18n.t("类型、能力和接口留空时按探测或默认值处理")}。`);
  },

  renderProviderPresets(select) {
    if (!select) return;
    select.innerHTML = `<option value="">${esc(VRouterI18n.t("自定义（手动填写）"))}</option>` +
      PROVIDER_PRESETS.filter(p=>select.id!=="regPreset"||p.registrationProtocol||p.protocol!=="pi").map((p) => `<option value="${esc(p.id)}">${esc(p.name)}${p.nativeOnly ? ' · '+esc(VRouterI18n.t('原生 Provider')) : ''}</option>`).join("");
  },
  applyProviderPreset(preset, fields) {
    if (!preset) return;
    $(fields.name).value = preset.name;
    $(fields.base).value = preset.base;
    $(fields.base).placeholder = preset.requiresGateway ? VRouterI18n.t('已授权的兼容网关地址') : preset.base;
    const note = $(fields.name === 'ufName' ? 'ufProviderNote' : 'regProviderNote');
    VRouterI18n.bind(note,'textContent',()=>VRouterI18n.t(preset.hint || '填写 Key 后测试并选择模型；模型版本和权限以上游实际返回为准。'));
    note.hidden = false;
    $(fields.protocol).value = preset.protocol;
    if(fields.protocol==='ufProtocol')this.catalogProviderId=preset.catalogId||'';
    if(fields.protocol==='regProtocol'&&preset.protocol==='pi')$(fields.protocol).value='chat_completions';
    $(fields.key).value = "";
    $(fields.key).placeholder = fields.keyPlaceholder || "sk-...";
    if (fields.model) {
      $(fields.model).value = "";
      $(fields.model).placeholder = preset.model || VRouterI18n.t("从上游模型列表选择");
    }
  },
  changeUpstreamLocation(value) { $("ufKind").value=value; },
  applyUpstreamPreset() {
    const preset = PROVIDER_PRESETS.find((p) => p.id === $("ufPreset").value);
    if (!preset) {this.catalogProviderId='';return;}
    this.applyProviderPreset(preset, {
      name: "ufName",
      base: "ufBaseURL",
      protocol: "ufProtocol",
      key: "ufAPIKey",
      model: "ufTestModel",
    });
    $("ufKind").value="cloud";$("ufKindChoice").value="cloud";
    $("ufNativeCredential").value="";
    this.setUpstreamModels([], { loaded: false });
    $('ufNativeProvider').value=preset.dshIds?.[0]||'';
    if(preset.nativeOnly){$('ufProtocol').value='pi';this.applyNativeProvider();}
    this.updateUpstreamProtocol();
  },
  applyNativeProvider(clearCredentials=false) {
    const p=NATIVE_PROVIDERS.find(p=>p.id===$('ufNativeProvider').value);
    if(p)$('ufBaseURL').value=p.base;
    if(clearCredentials){$('ufAPIKey').value='';$('ufNativeCredential').value='';}
    this.setUpstreamModels([],{loaded:false});this.renderProbeResult(null);
  },
  applyRegistrationProviderPreset() {
    const selected = PROVIDER_PRESETS.find((p) => p.id === $("regPreset").value);
    const preset=selected?.protocol==='pi'?{...selected,protocol:selected.registrationProtocol,base:selected.registrationBase}:selected;
    if (!preset) return;
    this.applyProviderPreset(preset, {
      name: "regName",
      base: "regBaseURL",
      protocol: "regProtocol",
      key: "regAPIKey",
      keyPlaceholder: VRouterI18n.t("供应商或模型服务自己的 key"),
    });
    this.updateRegistrationProtocol();
    $("regModelPickField").hidden = true;
    $("regProbeResult").hidden = true;
  },

  openUpstreamDialog(id, kind = "manual") {
    this.catalogProviderId='';
    this.singleModelAddition=false;
    const dlg = $("upstreamDialog");
    $("ufDomainsField").hidden = !!id; this.domainChoices("ufDomains");
    $("ufError").textContent = "";
    $('ufNativeProvider').innerHTML='<option value="">'+esc(VRouterI18n.t('选择原生 Provider'))+'</option>'+NATIVE_PROVIDERS.filter(p=>!['typesafe','qwen-token-plan-individual'].includes(p.id)).map(p=>`<option value="${esc(p.id)}">${esc(p.name)}</option>`).join('');
    $('ufNativeCredential').value='';$('ufNativeProvider').value='';
    $("ufProviderNote").hidden=true;
    this.renderProbeResult(null);
    this.setUpstreamModels([], { loaded: false });
    if (id) {
      const u = this.state.upstreams.find((x) => x.id === id);
      if (!u) return;
      VRouterI18n.bind($("upstreamDialogTitle"), "textContent", () => VRouterI18n.t("编辑上游"));
      this.catalogProviderId=u.protocol==='pi'?'':u.provider||'';
      $("ufId").value = u.id;
      $("ufKind").value = u.kind || "manual";
      $("ufPresetField").hidden = true;
      $("ufPreset").value = "";
      $("ufName").value = u.name;
      $("ufBaseURL").value = u.base_url;
      $("ufProtocol").value = u.protocol || "openai";
      $("ufAuthMode").value = u.auth_mode || "auto";
      this.showUpstreamAuthStatus(u);
      if(u.provider&&!NATIVE_PROVIDERS.some(p=>p.id===u.provider))$("ufNativeProvider").add(new Option(u.provider,u.provider));
      $("ufNativeProvider").value=u.provider||"";
      $("ufNativeCredential").placeholder=u.has_provider_credentials?VRouterI18n.t("已保存，留空保留原生凭据"):"{\"type\":\"api_key\",\"env\":{}}";
      $("ufVisibility").value = u.visibility === "private" ? "private" : "public";
      $("ufAPIKey").value = "";
      $("ufTestModel").value = u.protocol === "paddleocr" ? (u.model_ids || [])[0] || "" : "";
      $("ufAllowProbeFailure").checked = u.kind === "cloud";
      $("ufAsyncModel").value = (u.model_ids || [])[0] || "";
      const c = u.async_task || {};
      $("ufAsyncCreatePath").value = c.create_path || "";
      $("ufAsyncQueryPath").value = c.query_path || "";
      $("ufAsyncQueryParam").value = c.query_task_param || "taskId";
      $("ufAsyncTaskIDPath").value = c.task_id_path || "";
      $("ufAsyncStatusPath").value = c.status_path || "";
      $("ufAsyncResultPath").value = c.result_path || "";
      $("ufAsyncResultJSONPath").value = c.result_json_path || "";
      $("ufAsyncInputPath").value = c.input_path || "";
      $("ufAsyncSuccessStates").value = (c.success_states || []).join(", ");
      $("ufAsyncFailureStates").value = (c.failure_states || []).join(", ");
      $("ufAsyncDefaultInput").value = c.default_input ? JSON.stringify(c.default_input, null, 2) : "";
      $("ufAsyncPollMS").value = c.poll_interval_ms || 1000;
      $("ufAsyncTimeout").value = c.timeout_seconds || 300;
      const owned = this.state.models
        .filter((model) => model.upstream_id === u.id)
        .map((model) => ({ id: model.id, kind: model.kind, capabilities: model.capabilities, endpoints: model.endpoints }));
      this.setUpstreamModels(owned.length ? owned : (u.model_ids || []).map((model) => ({ id: model })));
      VRouterI18n.bind($("ufKeyHint"), "textContent", () => VRouterI18n.t("留空保持原密钥不变；密钥保存在本机，接口永不回显。"));
      VRouterI18n.bind($("ufBaseHint"), "innerHTML", () => u.kind === "cloud" ? this.cloudHintHTML() : VRouterI18n.t("可填 OpenAI 兼容 /v1、Anthropic API 地址；未写协议时默认 https，未写路径时默认 /v1。"));
    } else {
      $("upstreamForm").reset();
      this.clearNewUpstreamFields();
      $("ufId").value = "";
      $("ufKind").value = kind;
      $("ufPresetField").hidden = false;
      $("ufPreset").value = "";
      $("ufProtocol").value = "openai";
      this.showUpstreamAuthStatus(null);
      $("ufVisibility").value = "public";
      VRouterI18n.bind($("ufKeyHint"), "textContent", () => VRouterI18n.t("密钥保存在本机状态文件中，接口永不回显。"));
      if (kind === "cloud") {
        VRouterI18n.bind($("upstreamDialogTitle"), "textContent", () => VRouterI18n.t("添加上游"));
        $("ufName").placeholder = "ICTrek AI";
        $("ufBaseURL").placeholder = "https://ai.ictrek.com/v1";
        $("ufAllowProbeFailure").checked = true;
        $("ufBaseHint").innerHTML = this.cloudHintHTML();
      } else {
        VRouterI18n.bind($("upstreamDialogTitle"), "textContent", () => VRouterI18n.t("添加上游"));
        VRouterI18n.bind($("ufName"), "placeholder", () => VRouterI18n.t("例如 ICTrek AI / OpenAI / Anthropic"));
        $("ufBaseURL").placeholder = "https://api.example.com/v1";
        $("ufAllowProbeFailure").checked = false;
        VRouterI18n.bind($("ufBaseHint"), "textContent", () => VRouterI18n.t("可填 OpenAI 兼容 /v1、Anthropic API 地址；未写协议时默认 https，未写路径时默认 /v1。"));
      }
    }
    $("ufKindChoice").value=$("ufKind").value;
    this.updateUpstreamProtocol();
    dlg.showModal();
    if (!id) {
      requestAnimationFrame(() => {
        this.clearNewUpstreamFields();
      });
    }
  },

  cloudHintHTML() {
    return VRouterI18n.t("填写自己的模型服务地址与凭据。");
  },

  closeUpstreamDialog() {
    $("ufNativeCredential").value="";
    $("upstreamDialog").close();
  },

  upstreamAuthStatus(result) {
    const mode = result?.detected_auth_mode;
    if (mode === "bearer" || mode === "x_api_key") {
      return VRouterI18n.t("已探测的鉴权方式") + "： " + (mode === "bearer" ? "Authorization: Bearer" : "x-api-key");
    }
    return result?.auth_mode === "auto" && (result?.has_key || result?.effective_auth_mode)
      ? VRouterI18n.t("尚未确认鉴权方式") : "";
  },

  showUpstreamAuthStatus(result) {
    VRouterI18n.bind($("ufAuthStatus"), "textContent", () => this.upstreamAuthStatus(result));
  },

  updateUpstreamProtocol(fromUser=false) {
    $("ufAuthField").hidden = $("ufProtocol").value !== "anthropic";
    const native=$("ufProtocol").value==="pi";
    $("ufNativeFields").hidden=!native;
    if(native)VRouterI18n.bind($("ufBaseHint"),"textContent",()=>VRouterI18n.t("默认地址由原生目录按模型选择协议路径；修改地址可接入兼容的中转。区域与项目配置见原生凭据及 API 文档。"));
    if(!native)VRouterI18n.bind($("ufBaseHint"),"innerHTML",()=>$("ufKind").value==="cloud"?this.cloudHintHTML():VRouterI18n.t("可填 OpenAI 兼容 /v1、Anthropic API 地址；未写协议时默认 https，未写路径时默认 /v1。"));
    if(native&&fromUser)this.applyNativeProvider();
    const asyncTask = $("ufProtocol").value === "async_task";
    const paddleOcr = $("ufProtocol").value === "paddleocr";
    $("ufAsyncFields").hidden = !asyncTask;
    $("ufTestModel").closest(".field").hidden = asyncTask;
    $("ufTestHint").hidden = paddleOcr;
    VRouterI18n.bind(root.querySelector('label[for="ufTestModel"]'), "textContent", () =>
      VRouterI18n.t(paddleOcr || this.singleModelAddition ? "模型 ID" : "联通测试模型（可选）"));
    $("ufAllowProbeFailure").closest(".field").hidden = asyncTask || paddleOcr;
    $("ufSingleMetadata").hidden = asyncTask || paddleOcr || !this.singleModelAddition;
    $("ufModelsField").hidden = asyncTask || paddleOcr || this.singleModelAddition || !this.modelChoices.length;
    if (paddleOcr) VRouterI18n.bind($("ufBaseHint"), "textContent", () => VRouterI18n.t("填写 PaddleOCR Serving 服务根地址。检查配置后，用 OCR API 上传图片测试。"));
    VRouterI18n.bind($("ufProbe"), "textContent", () => asyncTask || paddleOcr ? VRouterI18n.t("检查配置") : VRouterI18n.t("测试"));
  },

  upstreamPayload() {
    validateProviderAddress($("ufBaseURL").value);
    const kind = $("ufKind").value || "manual";
    const payload = {
      kind,
      name: $("ufName").value.trim(),
      base_url: $("ufBaseURL").value.trim(),
      api_key: $("ufAPIKey").value,
      protocol: $("ufProtocol").value,
      visibility: $("ufVisibility").value,
      provider: this.catalogProviderId||'',
      test_model: $("ufTestModel").value.trim(),
      allow_probe_failure: $("ufAllowProbeFailure").checked,
    };
    if (payload.protocol === "anthropic") payload.auth_mode = $("ufAuthMode").value;
    if (!$("ufId").value) payload.domains = readChoices($("ufDomains"));
    if (payload.protocol === "paddleocr") {
      if (!payload.test_model) throw new Error(VRouterI18n.t('请填写模型 ID'));
      payload.models = [{id: payload.test_model}];
      return payload;
    }
    if(payload.protocol==='pi') {
      payload.provider=$('ufNativeProvider').value;
      if(!payload.provider)throw new Error(VRouterI18n.t('选择原生 Provider'));
      const raw=$('ufNativeCredential').value.trim();
      if(raw){try {payload.provider_credentials=JSON.parse(raw);}catch {throw new Error(VRouterI18n.t('原生凭据必须为有效的 JSON 对象'));}}
    }
    if(this.singleModelAddition && payload.protocol!=="async_task") {
      if(!payload.test_model)throw new Error(VRouterI18n.t('请填写模型 ID'));
      const found=this.modelChoices.find(m=>m.id===payload.test_model);
      const kind = $("ufSingleKind").value;
      const capabilities = readChoices($("ufSingleCapabilities"));
      const endpoints = readChoices($("ufSingleEndpoints"));
      const model = { id: payload.test_model };
      if (kind || capabilities.length || endpoints.length) {
        if (kind) model.kind = kind;
        if (capabilities.length) model.capabilities = capabilities;
        if (endpoints.length) model.endpoints = endpoints;
        model.metadata_override = true;
      } else if (found) {
        Object.assign(model, found);
      }
      const reasoning = $("ufSingleReasoning").value.trim();
      if (reasoning) {
        model.reasoning_control = JSON.parse(reasoning);
        model.metadata_override = true;
      }
      payload.models = [model];
    }
    if (!this.singleModelAddition && this.modelChoicesLoaded && payload.protocol !== "async_task") {
      payload.models = this.upstreamModelPayload();
    }
    if (payload.protocol === "async_task") {
      let defaultInput = {};
      const raw = $("ufAsyncDefaultInput").value.trim();
      if (raw) {
        try { defaultInput = JSON.parse(raw); }
        catch (_) { throw new Error(VRouterI18n.t("默认输入参数必须是有效的 JSON 对象")); }
        if (!defaultInput || Array.isArray(defaultInput) || typeof defaultInput !== "object") throw new Error(VRouterI18n.t("默认输入参数必须是 JSON 对象"));
      }
      payload.model = $("ufAsyncModel").value.trim();
      payload.async_task = {
        create_path: $("ufAsyncCreatePath").value.trim(),
        query_path: $("ufAsyncQueryPath").value.trim(),
        query_task_param: $("ufAsyncQueryParam").value.trim() || "taskId",
        task_id_path: $("ufAsyncTaskIDPath").value.trim(),
        status_path: $("ufAsyncStatusPath").value.trim(),
        result_path: $("ufAsyncResultPath").value.trim(),
        result_json_path: $("ufAsyncResultJSONPath").value.trim(),
        input_path: $("ufAsyncInputPath").value.trim(),
        success_states: this.listFromInput("ufAsyncSuccessStates"),
        failure_states: this.listFromInput("ufAsyncFailureStates"),
        default_input: defaultInput,
        poll_interval_ms: Number($("ufAsyncPollMS").value || 1000),
        timeout_seconds: Number($("ufAsyncTimeout").value || 300),
      };
    }
    return payload;
  },

  async probeUpstream() {
    $("ufProbe").disabled = true;
    $("ufError").textContent = "";
    this.renderProbeResult({ pending: true });
    try {
      const payload = this.upstreamPayload();
      if ($("ufId").value) payload.upstream_id = $("ufId").value;
      const result = await this.api("POST", "/api/v1/upstreams/probe", payload);
      if (result.ok) this.setUpstreamModels(result.model_details || result.models || [], { preserve: true });
      this.renderProbeResult(result);
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      this.renderProbeResult({ ok: false, error: err.message, base_url: $("ufBaseURL").value });
    } finally {
      $("ufProbe").disabled = false;
    }
  },

  probeDiagnostic(result) {
    const host = upstreamHost(result.base_url);
    const diagnosis = (result.test_error ? result.test_diagnosis : null) || result.diagnosis || result.test_diagnosis;
    const t = key => VRouterI18n.t(key);
    const reason = diagnosis?.code ? classifyModelTest(0,{code:diagnosis.code},diagnosis.reachability==="reachable") : null;
    return `<div class="hint">${t("选中的上游")}：${esc(host || t("未确认"))} · ${t("上游可达性")}：${t(reachabilityLabels[diagnosis?.reachability] || "未确认")}${reason ? " · " + t(resultLabels[reason.outcome]) : ""}</div>`;
  },

  renderProbeResult(result) {
    if (result?.protocol === "anthropic") this.showUpstreamAuthStatus(result);
    const el = $("ufProbeResult");
    if (!result) { el.hidden = true; el.className = "probe-result"; el.innerHTML = ""; return; }
    el.hidden = false;
    if (result.pending) { el.className = "probe-result"; VRouterI18n.bind(el, "textContent", () => VRouterI18n.t("正在测试…")); return; }
    if (result.protocol === "paddleocr" && result.ok) {
      el.className = "probe-result ok";
      VRouterI18n.bind(el, "textContent", () => VRouterI18n.t("配置有效。用 OCR API 上传图片，验证后端连通和识别结果。"));
      return;
    }
    el.className = "probe-result " + (result.ok ? "ok" : "bad");
    const models = result.models || [];
    VRouterI18n.bind(el, "innerHTML", () => this.probeDiagnostic(result) + (result.ok
      ? `<strong>${VRouterI18n.t("模型列表可用")}</strong><div class="hint mono">${esc(result.base_url || "")}</div><div class="hint">${models.length ? `${VRouterI18n.t("发现")} ${models.length} ${VRouterI18n.t("个模型")}：${esc(models.slice(0, 12).join(", "))}${models.length > 12 ? " …" : ""}` : VRouterI18n.t("模型列表为空")}</div>${result.protocol === "pi" ? `<div class="hint">${VRouterI18n.t("原生目录不代表账号已获得模型权限；填写具体模型进行轻量调用验证。")}</div>` : ""}${result.test_ok ? `<div class="hint">${VRouterI18n.t("指定模型联通测试通过")}</div>` : result.test_error ? `<div class="hint">${VRouterI18n.t("指定模型测试失败")}：${esc(result.test_error)}</div>` : ""}`
      : `<strong>${VRouterI18n.t("模型列表测试未通过")}</strong><div class="hint">${esc(result.error || VRouterI18n.t("未知错误"))}</div>${result.test_ok ? `<div class="hint">${VRouterI18n.t("但指定模型联通测试通过")}；${VRouterI18n.t("保存时会把该模型加入列表")}。</div>` : result.test_error ? `<div class="hint">${VRouterI18n.t("指定模型测试也失败")}：${esc(result.test_error)}</div>` : ""}<div class="hint">${VRouterI18n.t("仍可勾选")}“${VRouterI18n.t("探测失败也允许保存")}”，${VRouterI18n.t("让运行时返回上游的具体错误")}。</div>`));
  },

  async submitUpstream(event) {
    event.preventDefault();
    const id = $("ufId").value;
    $("ufSubmit").disabled = true;
    $("ufError").textContent = "";
    try {
      const payload = this.upstreamPayload();
      if (id) await this.api("PUT", `/api/v1/upstreams/${encodeURIComponent(id)}`, payload);
      else await this.api("POST", "/api/v1/upstreams", payload);
      this.closeUpstreamDialog();
      this.toast(id ? VRouterI18n.t("上游已更新") : VRouterI18n.t("上游已添加"));
      await this.refresh();
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      $("ufError").textContent = userErrorMessage(err);
    } finally {
      $("ufSubmit").disabled = false;
    }
    return false;
  },

  async refreshUpstream(id) {
    try {
      await this.api("POST", `/api/v1/upstreams/${encodeURIComponent(id)}/refresh`);
      this.toast(VRouterI18n.t("已刷新"));
      await this.refresh();
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      this.toast(VRouterI18n.t("刷新失败：") + err.message);
    }
  },

  async deleteUpstream(id, name) {
    if (!confirm(`${VRouterI18n.t("删除上游")}「${name}」？${VRouterI18n.t("其下模型将立即从网关移除")}。`)) return;
    try {
      await this.api("DELETE", `/api/v1/upstreams/${encodeURIComponent(id)}`);
      this.toast(VRouterI18n.t("已删除"));
      await this.refresh();
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}
      this.toast(VRouterI18n.t("删除失败：") + err.message);
    }
  },

  tryModel(qualified, upstream, placementId = "") {
    const placement=this.studioPlacementsFor(qualified,upstream).find(row=>row.deployment_id===placementId);
    if (placementId && !placement) {
      this.toast(VRouterI18n.t("所选执行节点暂不可用。"));
      return;
    }
    this.pgPlacementTarget=upstream==="app-image-studio"
      ? {qualified, upstream, id:placementId, name:placement ? this.studioPlacementName(placement) : ""}
      : null;
    this.switchTab("playground");
    setTimeout(() => {
      $("pgModel").value = qualified;
      this.renderPlaygroundEndpoints();
      if (upstream) {
        const match = !placement && this.playgroundEndpoint() && this.playgroundCandidates(qualified, this.playgroundEndpoint()).some(item => item.id === upstream);
        if (!match) {
          const endpoint = PG_ENDPOINTS.find(endpoint => (!placement || endpoint.id==="images") && this.playgroundCandidates(qualified, endpoint).some(item => item.id === upstream));
          if (endpoint) {
            $("pgEndpoint").value = endpoint.id;
            this.renderPlaygroundUpstreams();
            this.updatePlaygroundMode();
          } else {
            $("pgUpstream").value = "";
            this.showTestFailure(this.state.upstreams.find(item => item.id === upstream), {outcome:"failed",reachability:"unknown"});
            return;
          }
        }
        $("pgUpstream").value = upstream;
      }
      this.renderPlaygroundPlacement();
      $("pgInput").focus();
    }, 0);
  },

  // ---------- api docs ----------
  // Rendered live from GET /api/v1/apidoc, which the backend generates from
  // the same route table that registers its handlers — the page always shows
  // exactly what the running version serves.
  async renderApiDoc() {
    const container = $("apidocGroups");
    const previousHTML=container.innerHTML;
    clearTimeout(this.apiDocRetry);
    const request = this.apiDocRequest = (this.apiDocRequest || 0) + 1;
    const lang = VRouterI18n.locale.startsWith("zh") ? "zh-CN" : "en";

    // Clear the previous-language payload immediately while the new one loads.
    VRouterI18n.bind($("apidocIdentity"), "innerHTML", () => "");
    if(!previousHTML)VRouterI18n.bind(container, "innerHTML", () => `<div class="empty">${VRouterI18n.t("文档加载中…")}</div>`);
    let doc, contracts;
    try {
      const [description, contract, renderer] = await Promise.all([
        this.api("GET", `/api/v1/apidoc?lang=${lang}`),
        this.api("GET", `/api/v1/openapi.json?lang=${lang}`),
        loadApiContractRenderer(),
      ]);
      if (request !== this.apiDocRequest) return;
      doc = description;
      contracts = renderer.paths(contract, lang);
    } catch (err) {
      if(isSessionError(err)||isTemporaryReadFailure(err)){
        if(request!==this.apiDocRequest)return;
        if(isSessionError(err))recordDiagnostic("AUTH_REQUEST_REJECTED","api_docs_auth");
        VRouterI18n.bind(container,"innerHTML",()=>previousHTML||`<div class="empty">${VRouterI18n.t("文档加载中…")}</div>`);
        this.apiDocRetry=setTimeout(()=>{if(!this.disposed&&options.visible()&&this.state.tab==="apidoc")void this.renderApiDoc()},5000);
        return;
      }
      if (request !== this.apiDocRequest) return;
      VRouterI18n.bind(container, "innerHTML", () => `<div class="empty">${VRouterI18n.t("文档加载失败")}：${esc(VRouterI18n.t(err.sourceMessage || err.message))}</div>`);
      return;
    }

    const bases = doc.base_urls || {};
    VRouterI18n.bind($("serviceHeartbeatGuide"),"textContent",()=>VRouterI18n.t("手动上游与单模型是持久配置，不会过期。主动发现服务不可用时自动移除；程序注册服务按 heartbeat_after_seconds 发送心跳，heartbeat_timeout_seconds 默认 90 秒，兼容 ttl_seconds。healthy=false 立即下线；携带完整注册快照的心跳可在短暂掉线或网关重启后自动恢复。目录下线不释放运行中的资源，仍需停止确认。"));
    VRouterI18n.bind($("providerIntegrationGuide"),"textContent",()=>VRouterI18n.t("供应商目录来自 Models.dev，原生调用继续使用 pi-ai，其他兼容供应商复用现有代理；目录可离线使用，不代表账号已授权。")+" "+VRouterI18n.t("在模型与上游配置一次，VOS 内应用按权限共享使用。透明代理保留原有接口；原生 Provider 使用 pi-ai 处理厂商协议与鉴权，对外仍通过 v-scheduler 的对话、Responses 和 Messages 接口。原生凭据仅保存于应用私有目录，OAuth 需要已有授权凭据并可自动续期。应用注册也可提交 protocol=pi、provider 和 provider_credentials；心跳续租及调度流程保持不变。"));
    VRouterI18n.bind($("apidocIntro"), "innerHTML", () => table(
      [VRouterI18n.t("调用方"), VRouterI18n.t("地址")],
      [
        [VRouterI18n.t("VOS 内应用（正式地址）"), `<span class="mono">${esc(bases.internal)}</span><div class="hint">${VRouterI18n.t("容器网络直连")}，${VRouterI18n.t("内网免鉴权")}；${VRouterI18n.t("携带")} fastpath token ${VRouterI18n.t("则按用户归集")}</div>`],
        [VRouterI18n.t("VOS 内应用（兼容地址）"), (bases.compatibility_aliases || []).map(url => `<div class="mono">${esc(url)}</div>`).join("") + `<div class="hint">${VRouterI18n.t("正式地址统一使用 v-scheduler；其他名称均为兼容地址。新应用和已有应用后续适配均推荐使用 v-scheduler。")}</div>`],
        [VRouterI18n.t("局域网客户端"), `<span class="mono">${esc(lanBaseURL(bases))}</span><div class="hint">host-port ${VRouterI18n.t("为安装参数")} V_ROUTER_HOST_PORT（${VRouterI18n.t("默认")} 22888）</div>`],
        [VRouterI18n.t("同域页面 / 其他 VOS 应用前端"), `<span class="mono">${esc(bases.same_origin)}</span><div class="hint">${VRouterI18n.t("携带自身")} VOS fastpath token ${VRouterI18n.t("即可")}，${VRouterI18n.t("无需向")} V-Router ${VRouterI18n.t("注册")}</div>`],
        [
          VRouterI18n.t("鉴权"),
          doc.key_required
            ? VRouterI18n.t("已启用身份校验：请求可携带有效 VOS token 或 <span class='mono'>Authorization: Bearer &lt;key&gt;</span>")
            : VRouterI18n.t("内网免鉴权；宿主机端口暴露到不可信网络时建议在安装参数中开启"),
        ],
      ],
    ) + `<p class="hint">${VRouterI18n.t("8080、38120、6005 分别是网关、调度和模型管理入口。现有 host alias 保留。Ollama 容器内运行三个角色进程。")}</p>` + `<div class="hint" style="margin-top:10px">${VRouterI18n.t("以下文档由运行中的网关实时生成")}（v${esc(doc.version)}），${VRouterI18n.t("与当前版本支持的接口保持一致")}。</div>`);

    VRouterI18n.bind($("apidocIdentity"), "innerHTML", () => (doc.identity || [])
      .map(
        (row) => `<div class="ep"><div class="ep-head"><span class="pill kind">${esc(row.channel)}</span></div>
          <div class="ep-desc"><span class="mono">${esc(row.method)}</span></div>
          <div class="ep-desc">${esc(row.effect)}</div></div>`,
      )
      .join("") + (doc.integration || []).map(row => `<div class="ep"><strong>${esc(row.title)}</strong><div class="ep-desc">${esc(row.note)}</div><pre class="ep-example" data-copy="${esc(row.example)}">${esc(row.example)}</pre><button class="btn" onclick="app.copyExample(this)">${VRouterI18n.t("复制示例")}</button></div>`).join("") + `<div class="hint" style="margin-top:6px">${VRouterI18n.t("用量按用户归集")}，${VRouterI18n.t("可在")}「${VRouterI18n.t("总览")} · ${VRouterI18n.t("按用户")}」${VRouterI18n.t("查看")}。${VRouterI18n.t("上游按可见范围共享，修改与路由配置仅限所有者和管理员")}，${VRouterI18n.t("服务凭据使用独立")} Key ${VRouterI18n.t("身份与权限")}。</div>`);

    const authLabel = {
      public: VRouterI18n.t("无需鉴权"),
      inference: VRouterI18n.t("内网匿名 / Key / OIDC 归因"),
      manage: VRouterI18n.t("需 VOS 用户或网关 Key"),
    };
    VRouterI18n.bind(container, "innerHTML", () => (doc.groups || [])
      .map(
        (g) => `<section class="card">${g.id === "resource" ? `<details><summary><strong>${esc(g.title)}</strong> · ${g.endpoints.length} ${VRouterI18n.t("项操作")}</summary>` : `<h2>${esc(g.title)}</h2>`}` +
          g.endpoints
            .map(
              (e) => `
        <details class="ep">
          <summary class="ep-head">
            <span class="pill method m-${esc(e.method.toLowerCase())}">${esc(e.method)}</span>
            <span class="mono ep-path">${esc(e.path)}</span>
            <span class="muted">${esc(e.summary)}</span>
            <span class="auth-tag">${esc(authLabel[e.auth] || e.auth)}</span>
          </summary>
          <div class="ep-desc">${esc(e.desc)}</div>
          ${contracts[e.path.replaceAll('...}', '}')]?.[e.method.toLowerCase()] || ""}
          ${e.example ? `<pre class="ep-example" data-copy="${esc(e.example)}">${esc(e.example)}</pre>
            <button class="btn" onclick="app.copyExample(this)">${VRouterI18n.t("复制示例")}</button>` : ""}
        </details>`,
            )
            .join("") +
          `${g.id === "resource" ? "</details>" : ""}</section>`,
      )
      .join(""));
  },

  async downloadOpenAPI() {
    try {
      const lang = VRouterI18n.locale.startsWith("zh") ? "zh-CN" : "en";
      const doc = await this.api("GET", `/api/v1/openapi.json?lang=${lang}`);
      const url = URL.createObjectURL(new Blob([JSON.stringify(doc,null,2)],{type:"application/json"}));
      const a=document.createElement("a"); a.href=url; a.download="v-scheduler-openapi.json"; a.click(); setTimeout(()=>URL.revokeObjectURL(url),1000);
    } catch(err) {if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}this.toast(err.message);}
  },

  async copyExample(btn) {
    const text = btn.previousElementSibling?.dataset.copy || "";
    this.copyText(text);
  },

  // ---------- playground ----------
  pgAppend(role, text) {
    const empty = root.querySelector(".chat-empty");
    if (empty) empty.remove();
    const el = document.createElement("div");
    el.className = "msg " + role;
    el.textContent = text;
    $("pgChat").appendChild(el);
    $("pgChat").scrollTop = $("pgChat").scrollHeight;
    return el;
  },

  pgStop() {
    if (!this.pgRequest || this.pgRequest.signal.aborted) return;
    const requestId = this.pgQueueId;
    this.pgRequest.abort();
    if(requestId) void this.api('DELETE','/api/v1/inference-queue/'+encodeURIComponent(requestId)).catch(()=>{});
    $("pgSend").disabled = true;
  },
  async pgSend() {
    if (this.pgRequest) { this.pgStop(); return; }
    const input = $("pgInput");
    const text = input.value.trim();
    const model = $("pgModel").value;
    const endpoint = this.playgroundEndpoint();
    const pinned = $("pgUpstream").value;
    const target = this.pgPlacementTarget;
    const deploymentId = target ? target.id : $("pgPlacement").value;
    const placement = endpoint?.id==="images"
      ? this.studioPlacementsFor(model,pinned).find(row=>row.deployment_id===deploymentId) : null;
    const catalogModel = this.state.models.find(m => m.qualified === model);
    const native = catalogModel?.execution_placement?.deployment_id ? model : catalogModel?.id || model;
    if (!text || !model || !endpoint || !pinned || $("pgSend").disabled) return;
    if (target && (model!==target.qualified || pinned!==target.upstream || (target.id && !placement))) {
      this.toast(VRouterI18n.t("所选执行节点暂不可用。"));
      return;
    }
    input.value = "";
    this.pgAppend("user", text);
    const out = this.pgAppend("assistant", "…");
    const controller = new AbortController();
    this.pgRequest = controller;
    const timeout = new AbortController();
    const deadline = setTimeout(() => timeout.abort(), 180000);
    const upstreams = this.state.upstreams.slice();
    let selected = pinned === 'auto' ? undefined : upstreams.find(u => u.id === pinned);
    let upstreamResponded = false;
    let resolvedModel = native;
    let scope;
    const save = result => rememberModelTest(scope, selected?.id, resolvedModel, result, selected?.base_url);
    const failure = result => { save(result); out.remove(); this.showTestFailure(selected, result); };
    const queueId = crypto.randomUUID();
    this.pgQueueId = queueId;
    VRouterI18n.bind($("pgSend"), "textContent", () => VRouterI18n.t("停止"));
    const stream = endpoint.stream && $("pgStream").checked;
    const started = performance.now();
    let firstToken = null;
    let phase = "等待排队或服务响应";
    let queuePoll = false;
    let headersReceived = false;
    let queuePosition = null;
    let reasoningLength = 0;
    let answer = "";
    const showProgress = () => {
      const seconds = ((performance.now() - started) / 1000).toFixed(1);
      const status = `${VRouterI18n.t(phase)}${queuePosition===null?"":` · #${queuePosition}`} · ${seconds}s` + (reasoningLength ? ` · ${reasoningLength} ${VRouterI18n.t("思考字符")}` : "");
      $("pgMeta").textContent = status;
      if (!answer) out.textContent = status;
    };
    showProgress();
    const progressTimer = setInterval(() => {
      showProgress();
      if(queuePoll||controller.signal.aborted||timeout.signal.aborted||headersReceived)return;
      queuePoll=true;
      void this.api('GET','/api/v1/inference-queue').then(data=>{
        if(controller.signal.aborted||headersReceived)return;
        const entry=data.items.find(item=>item.request_id===queueId);
        queuePosition=entry?.position??null;
        if(entry)phase="等待计算资源";
      }).catch(()=>{}).finally(()=>{queuePoll=false});
    }, 1000);
    try {
      const headers = await this.authHeaders();
      // Resolve identity using exactly the credentials the gateway trial will use.
      const identity = await fetch(API + '/api/v1/auth/me', {headers, signal:AbortSignal.any([controller.signal, timeout.signal])})
        .then(res => res.ok ? res.json() : null).catch(() => null);
      scope = modelTestScope(API, identity);
      headers["Content-Type"] = "application/json";
      if (model !== 'auto') headers["X-VRouter-Upstream"] = pinned;
      headers["X-VScheduler-Queue-Wait-Seconds"] = "120";
      headers["X-VScheduler-Priority"] = $("pgPriority").value;
      headers["X-VScheduler-Preemptible"] = String($("pgPreemptible").checked);
      headers["X-VScheduler-Allow-Preemption"] = String($("pgAllowPreemption").checked);
      headers["X-VScheduler-Force-Admission"] = String($("pgForceAdmission").checked);
      headers["X-VScheduler-Request-ID"] = queueId;
      const body = this.playgroundRequestBody(endpoint.id, native, text, stream);
      if (placement) body.compute_deployment_id=placement.deployment_id;
      const selectedUpstream = this.state.upstreams.find(u => u.id === pinned);
      if (stream && endpoint.id === "chat" && model !== "auto"
          && selectedUpstream?.source === "v-scheduler" && selectedUpstream.protocol === "ollama") {
        body.stream_options = {include_usage: true};
      }
      const playgroundStreamEvent = stream ? await loadPlaygroundStreamParser() : null;
      const res = await fetch(API + "/v1" + endpoint.path, {
        method: "POST",
        headers,
        body: JSON.stringify(body),
        signal: AbortSignal.any([controller.signal, timeout.signal]),
      });
      const routed = res.headers.get("X-VRouter-Upstream");
      upstreamResponded = res.headers.get("X-VScheduler-Upstream-Responded") === "true";
      if (routed) selected = upstreams.find(u => u.id === routed) || {id:routed};
      if (model === 'auto') {
        const actual = res.headers.get("X-VScheduler-Auto-Model");
        resolvedModel = this.state.models.find(m => m.qualified === actual && m.upstream_id === routed)?.id;
      }
      if (!res.ok) {
        const payload = await res.json().catch(() => null);
        if (!upstreamResponded && isSessionError(apiError(payload,res.status))) throw apiError(payload,res.status);
        let result = classifyModelTest(res.status, payload, upstreamResponded);
        if (!upstreamResponded && result.outcome === "failed" && res.status === 503 && selected?.status?.state === "auth_failed") {
          result = {outcome:"auth", reachability:"reachable"};
        }
        failure(result);
        return;
      }
      headersReceived=true;
      queuePosition=null;
      phase = "等待模型输出";
      showProgress();
      if (!stream) {
        const data = await res.json();
        if (data.object==="image_studio.generation.job" && endpoint.id==="images") {
          const signal=AbortSignal.any([controller.signal,timeout.signal]);
          const jobId=data.id;
          if (typeof jobId!=="string" || !/^(?:job_\d{8}_\d{6}_[0-9a-f]{8}|[0-9a-f-]{32,36})$/.test(jobId)) {
            throw new Error(VRouterI18n.t("图像任务返回无效标识"));
          }
          let job=data.image_studio_job;
          while (job && ["queued","running"].includes(job.status)) {
            await new Promise(resolve=>setTimeout(resolve,1500));
            signal.throwIfAborted();
            job=await this.studioGet("/jobs/"+encodeURIComponent(jobId),signal);
          }
          if (job?.status!=="succeeded") throw new Error(VRouterI18n.t("图像任务失败"));
          answer=VRouterI18n.t("图像生成成功")+" · "+jobId;
          if (target || placement) answer += " · "+(target?.name || (placement ? this.studioPlacementName(placement) : VRouterI18n.t("主节点")));
        } else {
          answer = this.playgroundText(endpoint.id, data);
        }
        out.textContent = answer;
      } else {
        const reader = res.body.getReader();
        const decoder = new TextDecoder();
        let buf = "";
        const consumeLine = line => {
          line = line.trim();
          if (!line.startsWith("data:")) return;
          const payload = line.slice(5).trim();
          if (!payload || payload === "[DONE]") return;
          let event;
          try { event = playgroundStreamEvent(endpoint.id, payload); } catch (error) {
            if (error.code === 'INVALID_STREAM_EVENT') throw new Error(VRouterI18n.t("流式响应包含无效数据"));
            throw error;
          }
          if (event.reasoning) {
            reasoningLength += event.reasoning.length;
            phase = "模型正在思考";
          }
          if (event.text) {
            if (firstToken === null) firstToken = performance.now() - started;
            phase = "正在接收回复";
            answer += event.text;
            out.textContent = answer;
            $("pgChat").scrollTop = $("pgChat").scrollHeight;
          }
          showProgress();
        };
        for (;;) {
          const { done, value } = await reader.read();
          if (done) {
            buf += decoder.decode();
            if (buf.trim()) consumeLine(buf);
            break;
          }
          buf += decoder.decode(value, { stream: true });
          let idx;
          while ((idx = buf.indexOf("\n")) >= 0) {
            const line = buf.slice(0, idx);
            buf = buf.slice(idx + 1);
            consumeLine(line);
          }
        }
      }
      if (!answer) throw new Error(VRouterI18n.t(reasoningLength ? "模型仅返回思考内容，未返回正文" : "模型未返回正文"));
      save({outcome:"passed", reachability:"reachable"});
      const total = performance.now() - started;
      VRouterI18n.bind($("pgMeta"), "textContent", () => `${endpoint.label} · ${this.modelLabel(model, pinned)} · ${VRouterI18n.t("上游")} ${res.headers.get("X-VRouter-Upstream") || pinned || VRouterI18n.t("未知")}（${VRouterI18n.t("指定")}） · ${VRouterI18n.t("总耗时")} ${(total / 1000).toFixed(2)}s` +
        (firstToken !== null ? ` · ${VRouterI18n.t("首")} token ${(firstToken / 1000).toFixed(2)}s` : ""));
    } catch (err) {
      if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","playground_auth");input.value=text;out.textContent=VRouterI18n.t("连接恢复后可重试，输入已保留。");return;}
      if (controller.signal.aborted) {
        out.textContent = answer || VRouterI18n.t("已停止生成");
        VRouterI18n.bind($("pgMeta"), "textContent", () => VRouterI18n.t("已停止生成"));
      } else {
        failure(timeout.signal.aborted
          ? {outcome:"timeout", reachability:upstreamResponded ? "reachable" : "unknown"}
          : classifyModelTest(0, {error:err}, upstreamResponded));
      }
    } finally {
      clearTimeout(deadline);
      clearInterval(progressTimer);
      this.pgRequest = null;
      $("pgSend").disabled = false;
      VRouterI18n.bind($("pgSend"), "textContent", () => VRouterI18n.t("发送"));
    }
  },
  playgroundRequestBody(endpoint, model, text, stream) {
    if (endpoint === 'decisions') {
      const input = JSON.parse(text);
      if (!input || typeof input !== 'object' || Array.isArray(input) || input.input == null || !Array.isArray(input.questions)) {
        throw new Error('OpenAI Decisions requires input and questions');
      }
      return { ...input, model };
    }
    if (endpoint === 'systemone') return systemOneRequest(model, text);
    if (endpoint === "responses") return { model, stream, input: text, store: false };
    if (endpoint === "messages") return { model, stream, max_tokens: 1024, messages: [{ role: "user", content: text }] };
    if (endpoint === "completions") return { model, stream, prompt: text, max_tokens: 1024 };
    if (endpoint === "embeddings") return { model, input: text };
    if (endpoint === "images" || endpoint === "videos") return { model, prompt: text };
    return { model, stream, messages: [{ role: "user", content: text }] };
  },
  playgroundText(endpoint, data) {
    if (['systemone', 'decisions'].includes(endpoint)) return JSON.stringify(data, null, 2);
    if (endpoint === "responses") return data.output_text || data.output?.flatMap(o => o.content || []).map(c => c.text || "").join("") || JSON.stringify(data);
    if (endpoint === "messages") return data.content?.map(c => c.text || "").join("") || JSON.stringify(data);
    if (endpoint === "completions") return data.choices?.[0]?.text ?? JSON.stringify(data);
    if (endpoint === "embeddings") return `${VRouterI18n.t("向量")} ${data.data?.length || 0} ${VRouterI18n.t("条")} · ${VRouterI18n.t("维度")} ${data.data?.[0]?.embedding?.length || 0}`;
    if (endpoint === "videos") return JSON.stringify(data, null, 2);
    return data.choices?.[0]?.message?.content ?? JSON.stringify(data);
  },
};

// ---------- helpers ----------
function chipWithCopy(label, url) {
  if (!url) return "";
  return `<span class="endpoint-chip">${esc(label)} · ${esc(url)}<button class="copy" title="${VRouterI18n.t("复制")}">${COPY_SVG}</button></span>`;
}
function stat(icon, num, label) {
  return `<div class="stat"><div class="stat-icon">${icon}</div><div><div class="num">${num}</div><div class="label">${label}</div></div></div>`;
}
function kindLabel(kind) {
  return { virtual: VRouterI18n.t("虚拟模型"), registered: VRouterI18n.t("注册后端"), local: VRouterI18n.t("本地"), manual: VRouterI18n.t("手动"), cloud: VRouterI18n.t("云端") }[kind] || kind;
}
function jsArg(value) { return esc(JSON.stringify(value ?? '')); }
function choiceMarkup(options, values = []) {
  const known = new Set(options.map(([id]) => id));
  const rows = [...options, ...values.filter(id => !known.has(id)).map(id => [id, id])];
  return rows.map(([id, label]) => `<label class="check"><input type="checkbox" value="${esc(id)}" ${values.includes(id) ? 'checked' : ''} ${!known.has(id) ? 'disabled' : ''}/><span data-option-label="${esc(label)}">${esc(VRouterI18n.t(label))}</span></label>`).join('');
}
function setChoices(element, options, values) { element.innerHTML = choiceMarkup(options, values); }
function readChoices(element) { return [...(element?.querySelectorAll('input[type="checkbox"]:checked') || [])].map(input => input.value); }
function splitList(value) {
  return String(value ?? "").split(/[\n,， ]+/).map((s) => s.trim()).filter(Boolean);
}
function modelKindOptions(kind) {
  return [
    ["", VRouterI18n.t("自动（按接口/能力推断）")],
    ["chat", VRouterI18n.t("对话")],
    ["embedding", "Embedding"],
    ["unknown", VRouterI18n.t("由上游决定")],
  ].map(([value, label]) => `<option value="${value}" ${kind === value ? "selected" : ""}>${esc(label)}</option>`).join("");
}
/** table(headers, rows, rightAlignCols) — rows contain pre-escaped HTML. */
function table(headers, rows, rightAlign = []) {
  const head = headers.map((h, i) => `<th class="${rightAlign[i] ? "num" : ""}">${h}</th>`).join("");
  const body = rows.map((r) => `<tr>${r.map((c, i) => `<td class="${rightAlign[i] ? "num" : ""}">${c}</td>`).join("")}</tr>`).join("");
  return `<div class="table-wrap"><table><thead><tr>${head}</tr></thead><tbody>${body}</tbody></table></div>`;
}
const iconServer = () => '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><rect x="3" y="4" width="18" height="7" rx="1.5"/><rect x="3" y="13" width="18" height="7" rx="1.5"/><path d="M7 7.5h.01M7 16.5h.01"/></svg>';
const iconLayers = () => '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 2 3 7l9 5 9-5-9-5z"/><path d="M3 12l9 5 9-5"/><path d="M3 17l9 5 9-5"/></svg>';
const iconActivity = () => '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22 12h-4l-3 9L9 3l-3 9H2"/></svg>';
const iconTimer = () => '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="13" r="8"/><path d="M12 9v4l2 2M9 2h6"/></svg>';

const localeChanged = () => {
  // Rerender chrome, keeping the chat transcript and edited form values intact.
  const ids = ["pgModel", "pgEndpoint", "pgUpstream", "pgPriority"];
  const selected = ids.map(id => $(id).value);
  const streaming = $("pgStream").checked;
  app.renderAll(true);
  for (const id of ["ufPreset", "regPreset"]) {
    const select = $(id), value = select.value;
    app.renderProviderPresets(select);
    select.value = value;
  }
  root.querySelectorAll(".uf-model-kind").forEach(select => { const value = select.value; select.innerHTML = modelKindOptions(value); });
  root.querySelectorAll("[data-option-label]").forEach(node => {node.textContent = VRouterI18n.t(node.dataset.optionLabel);});
  ids.forEach((id, index) => { if ([...$(id).options].some(option => option.value === selected[index])) $(id).value = selected[index]; });
  $("pgStream").checked = streaming;
  app.updatePlaygroundMode();
  if ($("aboutDialog").open) app.openAbout();
  if ($("upstreamDialog").open) app.updateUpstreamProtocol();
  if (app.state.tab === "apidoc") app.renderApiDoc();
};
window.app = app;
const started = app.start();
return { started, updatePrivileges: () => app.renderUser(app.state.status), select: tab => app.switchTab(tab), updateLocale: () => { i18n.apply(); localeChanged(); }, dispose: () => { app.disposed=true;clearTimeout(app.apiDocRetry);app.pgStop(); clearInterval(app.state.timer); if(window.app===app)delete window.app; } };

}
