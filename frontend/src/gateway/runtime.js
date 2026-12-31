import {readingPosition} from '../reading-position.js';
import {meshExamples,shareExamples} from './share-examples.js';
import { bindSpeedTooltips } from './model-speed.js';
import NATIVE_PROVIDERS from '../../../providers/presets.json' with {type:'json'};
import { catalogNodes, modelCatalog } from './model-catalog.js';
import {apiError,authenticatedFetch,isTemporaryReadFailure,lanBaseURL} from '../http-client.js';
import {vosAccessPrefix} from '../vos-path.js';
import {recordDiagnostic,isSessionError,userErrorMessage} from '../diagnostics.js';
import { createGatewayI18n } from './locale.js';
import { classifyModelTest, lastModelTest, modelTestScope, rememberModelTest, resultLabels, reachabilityLabels, upstreamHost } from './model-test.js';
import { browserOperation } from './playground-stream.js';
import { CAPABILITIES, ENDPOINTS, modelOptions } from './model-options.js';
export function mountGateway(root, options) {
// Do not replace catalog rows under an active pointer, selection or editor.
let quietUntil=0;
const interacting=()=>{quietUntil=performance.now()+1200;};
root.addEventListener('pointerdown',interacting);
root.addEventListener('scroll',interacting,true);
function interactingWithGateway(){
  const selection=root.getSelection?.() ?? window.getSelection();
  return performance.now()<quietUntil || root.host.matches(':active')
    || root.activeElement?.matches('input,textarea,select,[contenteditable]')
    || root.querySelector('dialog[open]')
    || (selection && !selection.isCollapsed && root.contains(selection.anchorNode));
}
const {effectiveMetadata,providerPresets,replaceProviderCatalog} = modelOptions(options.browserRust);
const playgroundOperation = browserOperation(options.browserRust, 'playground');
const playground = input => playgroundOperation(JSON.stringify(input));
const formsOperation=browserOperation(options.browserRust,'gateway_forms');
const formView=browserOperation(options.browserRust,'gateway_form_view');
const examplesOperation=browserOperation(options.browserRust,'gateway_examples');
const speedOperation=browserOperation(options.browserRust,'gateway_speed');
const speedLabels=speedOperation(JSON.stringify({operation:'labels'}));
const docsOperation=browserOperation(options.browserRust,'gateway_docs');
const docsLabels=docsOperation(JSON.stringify({operation:'labels'}));
const overviewOperation=browserOperation(options.browserRust,'gateway_overview');
const overviewLabels=overviewOperation(JSON.stringify({operation:'labels'}));
const catalogOperation=browserOperation(options.browserRust,'gateway_catalog_view');
const catalogLabels=catalogOperation(JSON.stringify({operation:'labels'}));
const circuitTime=upstream=>upstream.status?.circuit_open_until?new Date(upstream.status.circuit_open_until).toLocaleTimeString():'';
const catalogActions=new Set(['deploymentSpeed','deploymentBudget','deploymentRestore','deploymentDirect','openModelDialog','openModelDomains','openModelKey','openRouting','setDeploymentDirect',
 'setModelDirect','setVosShare','openVosShare','openBudgetDialog','restoreBudget','tryModel','openModelCall','openModelSpeed','openAutoRouting',
 'openUpstreamDialog','refreshUpstream','deleteUpstream','unregisterService','openWeightManagement']);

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

const TAB_TITLES = { overview: "总览", models: "模型", upstreams: "上游", playground: "试聊", apidoc: "API 文档" };
const PG_ENDPOINTS = playground({operation:'endpoints'});
const AUTO_ROUTE = {id:'auto', name:'Auto'};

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
    const handleCatalogAction=event=>{
      const control=event.target.closest?.('[data-gateway-action]');
      if(control&&catalogActions.has(control.dataset.gatewayAction)){
        const args=JSON.parse(control.dataset.gatewayArgs);
        void this[control.dataset.gatewayAction](...args);
      }
    };
    for (const name of ['apidocGroups','apidocIdentity']) {
      $(name).addEventListener('click', event => {
        const button = event.target.closest?.('[data-copy-example]');
        if (button) void this.copyText(button.previousElementSibling.textContent);
      });
    }
    $('ufModels').addEventListener('change',event=>{
      if (event.target.matches('input[data-model-select]')) this.updateUpstreamModelsHint();
    });
    $('modelsTable').addEventListener('click',handleCatalogAction);
    $('upstreamsTable').addEventListener('click',handleCatalogAction);
    $('modelsTable').addEventListener('toggle',event=>{
      const {toggle,key}=event.target.dataset;
      if(toggle==='group')this.rememberCatalogGroup(key,event.target.open);
      if(toggle==='action')this.rememberCatalogAction(key,event.target.open);
    },true);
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
      if (options.visible() && !document.hidden && this.state.tab !== "playground" && this.state.tab !== "apidoc" && !interactingWithGateway()) this.refresh(true);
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

  async refresh(background=false) {
    const sequence=this.refreshSequence=(this.refreshSequence||0)+1;
    try {
      const [status, models, upstreams, usage, providerCatalog, identity] = await Promise.all([
        this.api("GET", "/api/v1/status"),
        this.api("GET", "/api/v1/models"),
        this.api("GET", "/api/v1/upstreams"),
        this.api("GET", "/api/v1/usage?period=" + encodeURIComponent(this.state.usagePeriod)),
        this.providerCatalogPromise ||= this.api("GET", "/api/v1/provider-catalog").catch(()=>null),
        this.api("GET", "/api/v1/auth/me").catch(()=>null),
      ]);
      if(this.disposed || sequence!==this.refreshSequence || (background && interactingWithGateway())) return;
      if(providerCatalog?.providers&&this.providerCatalogRevision!==providerCatalog.revision){
        replaceProviderCatalog(providerCatalog.providers);this.providerCatalogRevision=providerCatalog.revision;
        for(const id of ['ufPreset','regPreset']){const select=$(id),value=select.value;this.renderProviderPresets(select);select.value=value;}
      }
      const admin = status.is_admin === true;
      this.state = {
        ...this.state,
        status,
        models: models.models,
        vosShares: models.vos_shares || [],
        vosBinding: models.vos_binding,
        domainCatalog: models.domain_catalog || [],
        upstreams: upstreams.upstreams,
        playgroundRoutes: playground({operation:'catalog',models:models.models,upstreams:upstreams.upstreams}),
        playgroundUpstreams: new Map(upstreams.upstreams.map(upstream=>[upstream.id,upstream])),
        usage,
        testScope: modelTestScope(API, identity),
        budgets: admin ? this.state.budgets : [],
      };
      this.showError("");
      if(this.state.tab==='models') {
        void this.checkUnavailableServices();
        void this.loadCatalogNodes();
      }
      const restore = background ? readingPosition(root) : null;
      this.renderAll();
      restore?.();
      if (this.state.tab === "apidoc") this.renderApiDoc();
      if (admin) this.loadBudgets();
      else this.state.deploymentPolicies=[];
      void this.loadStudioPlacements();
      void this.loadVoicePlacements();
    } catch (err) {
      if(this.disposed || sequence!==this.refreshSequence) return;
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
    this.renderModels(true);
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
    this.renderModels(true);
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
    this.renderModels(true);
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
    let policies=[];
    try {
      const result=await this.api("GET","/scheduler/api/v1/deployment-policies");
      policies=result?.data?.items||[];
    } catch (err) {
      if(seq===this.budgetSeq && !isSessionError(err) && err.status!==404) this.toast(userErrorMessage(err));
    }
    if(seq!==this.budgetSeq || !this.state.status?.is_admin) return;
    this.state.deploymentPolicies=policies;
    this.renderModels(true);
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

  renderOverview() {
    const status=this.state.status;
    if(!status)return;
    const bases=status.base_urls||{};
    const labels=Object.fromEntries(overviewLabels.map(label=>[label,VRouterI18n.t(label)]));
    const view=overviewOperation(JSON.stringify({
      status,labels,usage:this.state.usage,models:this.state.models,
      query:this.state.usageQuery,sort:this.state.usageSort,period:this.state.usagePeriod,
      addresses:{internal:bases.internal,lan:lanBaseURL(bases),same_origin:bases.same_origin||API+'/v1'},
    }));
    for(const [id,key] of [
      ['overviewHero','hero'],['overviewStats','stats'],['usageSummary','summary'],
      ['usagePerModel','per_model'],['usagePerUpstream','per_upstream'],['usagePerUser','per_user'],['usageRecent','recent'],
    ])$(id).innerHTML=view[key];
    $('usageCoverage').textContent=view.coverage;
    $('usageSince').textContent=view.since;
    $('usageSort').value=this.state.usageSort;
    for(const button of root.querySelectorAll('.usage-period button')){
      const active=button.dataset.period===view.period;
      button.classList.toggle('active',active);
      button.setAttribute('aria-pressed',String(active));
    }
    for(const button of root.querySelectorAll('#overviewHero .copy'))button.onclick=()=>this.copyText(button.dataset.url);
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
  renderModels(background=false) {
    clearTimeout(this.catalogRetry);
    if(this.disposed) return;
    if(background && interactingWithGateway()){
      this.catalogRetry=setTimeout(()=>this.renderModels(true),400);
      return;
    }
    const context=this.catalogNodeContext;
    const groups=groupCatalog(this.state.upstreams,this.state.models,this.catalogGrouping,this.catalogQuery,VRouterI18n.t,context);
    const placements=[];
    const configured=new Set(this.state.upstreams.map(upstream=>upstream.id));
    const labels=new Set(catalogLabels);
    for(const group of groups){
      labels.add(group.name);
      for(const upstream of group.upstreams){
        upstream.source_label=sourceLabel(upstream.source);
        upstream.known=configured.has(upstream.id);
        upstream.circuit_display=circuitTime(upstream);
        labels.add(upstream.source_label);
        labels.add(upstream.name||upstream.id);
        upstream.catalogModels=upstream.catalogModels.map(model=>{
          labels.add(model.upstream_name);
          const targets=this.catalogPlacementsFor(model);
          const offset=placements.length;
          for(const placement of [model.virtual?undefined:model.execution_placement,...targets]){
            placements.push({upstream,model,placement});
          }
          const delegated_executor=upstream.scheduler?.mode==="delegated" && upstream.scheduler.executor_id?.startsWith?.("app-remote-") ? upstream.scheduler.executor_id : "";
          return {model,delegated_executor,placements:targets,offset,test:this.testResultText(model.upstream_id,model.id),budget:this.budgetFor(model)};
        });
      }
    }
    const names=catalogNodeNames(placements.map(({upstream,model,placement})=>({
      upstream:{id:upstream.id,name:upstream.name,source:upstream.source,kind:upstream.kind,base_url:upstream.base_url},
      model:{id:model.id,execution_placement:model.execution_placement},placement,
    })),context,VRouterI18n.t);
    for(const group of groups)for(const upstream of group.upstreams)for(const row of upstream.catalogModels){
      row.nodes=names.slice(row.offset,row.offset+row.placements.length+1);
      for(const name of row.nodes)labels.add(name);
    }
    for(const domain of this.state.domainCatalog||[])labels.add(domain.name);
    for(const [,label] of CAPABILITIES)labels.add(label);
    const view=catalogOperation(JSON.stringify({
      groups,deployment_policies:this.state.status?.is_admin?this.state.deploymentPolicies:[],labels:Object.fromEntries([...labels].filter(Boolean).map(label=>[label,VRouterI18n.t(label)])),domain:'catalog',
      capabilities:Object.fromEntries(CAPABILITIES),domains:this.state.domainCatalog||[],query:this.catalogQuery,
      admin:this.state.status?.is_admin===true,open_groups:[...this.catalogOpen],open_actions:[...this.catalogActionOpen],
    }));
    $('catalogCount').textContent=view.count;
    const binding=this.state.vosBinding;
    $('vosBinding').hidden=!binding;
    $('vosBindingTitle').textContent=binding?'VOS · '+binding.username+'  /  Console · '+(binding.account||'—'):'';
    $('vosBindingNote').textContent=this.bindingNote();
    $('vosBindingRefresh').onclick=()=>this.refresh();
    const shares=$('vosShareList');
    if(shares){shares.hidden=!this.state.vosShares?.length;shares.onclick=()=>this.openVosShare('');}
    if($('vosShareDialog')?.open)this.renderVosShare();
    if(this.lastCatalogMarkup!==view.html){
      const restore = background ? readingPosition($('modelsTable')) : null;
      $('modelsTable').innerHTML=view.html;
      restore?.();
      this.lastCatalogMarkup=view.html;
    }
  },
  modelLabel(id, upstreamId) {
    return this.state.models.find(m => m.qualified === id && (!upstreamId || m.upstream_id === upstreamId))?.name || id;
  },

  testResultText(upstream, model) {
    const result = lastModelTest(this.state.testScope, upstream, model);
    const t = key => VRouterI18n.t(key);
    return result ? `${t(resultLabels[result.outcome])} · ${new Date(result.at).toLocaleString(VRouterI18n.locale)}` : t("尚未测试");
  },

  showTestFailure(upstream, result, detail = []) {
    const host = upstreamHost(upstream?.base_url);
    const name = upstream?.name || upstream?.id;
    const t = key => VRouterI18n.t(key);
    this.pgAppend("error", [
      t(resultLabels[result.outcome]),
      ...detail,
      `${t("选中的上游")}：${[name, host].filter(Boolean).join(" · ") || t("未确认")}`,
      `${t("上游可达性")}：${t(reachabilityLabels[result.reachability])}`,
    ].join("\n"));
  },

  deploymentPolicy(key) {
    return this.state.deploymentPolicies?.find(row=>row.executor_id===key);
  },
  async writeDeployment(policy,change) {
    const {executor_id,deployment_id,model_id}=policy;
    await this.api("PUT","/scheduler/api/v1/deployment-policies",{executor_id,deployment_id,model_id,...change});
    await this.loadBudgets();
  },
  async deploymentDirect(key,direct) {
    const p=this.deploymentPolicy(key);
    if(!p) return;
    try {
      await this.writeDeployment(p,{direct});
      this.toast(VRouterI18n.t(direct?"该部署已直接放行":"该部署已恢复调度准入"));
    } catch(err){this.toast(userErrorMessage(err));}
  },
  async deploymentRestore(key) {
    const p=this.deploymentPolicy(key);
    if(!p||!confirm(VRouterI18n.t("恢复默认预算")+" · "+p.model_id+" · "+p.node_id+"?")) return false;
    try {
      await this.writeDeployment(p,{restore:true});
      this.toast(VRouterI18n.t("已恢复默认预算"));
      return true;
    } catch(err){this.toast(userErrorMessage(err));return false;}
  },
  deploymentBudget(key) {
    const p=this.deploymentPolicy(key);
    if(p) this.openBudgetDialog(p.model_id,p.app_id,p);
  },
  async deploymentSpeed(key) {
    const p=this.deploymentPolicy(key);
    if(!p) return;
    const dialog=$("modelSpeedDialog"),request=Symbol();
    this.speedRequest=request;
    $("streamSpeedHint").hidden=true;
    $("modelSpeedName").textContent=p.model_id+" · "+p.node_id;
    VRouterI18n.bind($("modelSpeedBody"),"innerHTML",()=>VRouterI18n.t("正在加载速度趋势…"));
    if(!dialog.open) dialog.showModal();
    try {
      const r=await this.api("GET","/scheduler/api/v1/deployment-policies/"+encodeURIComponent(key)+"/history");
      if(this.speedRequest!==request||!dialog.open) return;
      VRouterI18n.bind($("modelSpeedBody"),"innerHTML",()=>catalogOperation(JSON.stringify({
        operation:"deployment_history",points:(r.data.items||[]).map(row=>({...row,display_time:new Date(row.time).toLocaleString(VRouterI18n.locale)})),
        labels:Object.fromEntries(catalogLabels.map(label=>[label,VRouterI18n.t(label)]))
      })).html);
    } catch(err){if(this.speedRequest===request) $("modelSpeedBody").textContent=userErrorMessage(err);}
  },
  async openModelSpeed(model, upstream, name) {
    const dialog = $("modelSpeedDialog");
    const request = Symbol();
    this.speedRequest = request;
    $("streamSpeedHint").hidden=false;
    $("modelSpeedName").textContent = name;
    VRouterI18n.bind($("modelSpeedBody"), "innerHTML", () => `<p role="status">${VRouterI18n.t("正在加载速度趋势…")}</p>`);
    if (!dialog.open) dialog.showModal();
    try {
      const params = new URLSearchParams({model, upstream_id: upstream});
      const result = await this.api("GET", "/api/v1/model-speed?" + params);
      if (this.speedRequest !== request || !dialog.open) return;
      VRouterI18n.bind($("modelSpeedBody"), "innerHTML", () => {
        const format = new Intl.NumberFormat(VRouterI18n.locale, {maximumFractionDigits:2});
        const fields = ['output_tokens','tokens_per_second','ttft_ms','concurrency','aggregate_tokens_per_second','observed_seconds'];
        const points = (result.points||[]).map(row=>({...row,display_time:new Date(row.time).toLocaleString(VRouterI18n.locale)}));
        const throughput = result.throughput_by_concurrency||[];
        const formatted = Object.fromEntries([...points,...throughput].flatMap(row=>fields.flatMap(field=>
          Number.isFinite(row[field]) ? [[row[field],format.format(row[field])]] : [])));
        return speedOperation(JSON.stringify({points,throughput,formatted,auto:upstream==='auto',
          labels:Object.fromEntries(speedLabels.map(label=>[label,VRouterI18n.t(label)])),
        }));
      });
    } catch (error) {
      if (this.speedRequest === request && dialog.open) {
        $("modelSpeedBody").innerHTML = `<p role="alert">${esc(userErrorMessage(error))}</p>`;
      }
    }
  },
  openModelKey(upstreamId, model) { options.manageKey?.(upstreamId, model); },
  openModelCall(qualified, upstreamId, placementId = "", mode = "key") {
    const model = this.state.models.find(m => m.qualified === qualified && m.upstream_id === upstreamId);
    if (!model) return;
    const upstream = this.state.upstreams.find(u => u.id === upstreamId);
    const placement=this.catalogPlacementsFor(model).find(item=>item.deployment_id===placementId);
    if (placementId && !placement) {
      this.toast(VRouterI18n.t("所选执行节点暂不可用。"));
      return;
    }
    const bases = this.state.status?.base_urls || {};
    const voiceOnly = placement && upstreamId === "app-v-voice";
    if (voiceOnly && mode === "key") mode = "vos";
    const {hostname} = window.location;
    const needsHost = !API || Boolean(vosAccessPrefix(API)) || ["localhost","127.0.0.1","[::1]"].includes(hostname);
    const origin = needsHost ? "https://<vos-host>:1180" : window.location.origin;
    const base = mode === "vos" ? origin + (bases.same_origin || "/api/com.ictrek.v-scheduler/v1")
      : mode === "key" ? lanBaseURL(bases, needsHost ? "<vos-host>" : hostname) : bases.internal || "http://v-scheduler:8080/v1";
    const {examples,deployment,voice,declared,login,scriptLogin}=examplesOperation(JSON.stringify({
      model,upstream,placement,base,mode,origin,api:base.replace(/\/v1\/?$/, ""),
    }));
    for (const button of $("modelCallModes").querySelectorAll("button")) {
      button.disabled = Boolean(voiceOnly && button.dataset.mode === "key");
      button.setAttribute("aria-pressed", String(mode === button.dataset.mode));
      button.onclick = () => this.openModelCall(qualified, upstreamId, placementId, button.dataset.mode);
    }
    $("modelCallHostHint").hidden = mode === "internal" || !needsHost;
    $("modelCallPlacementField").hidden=upstreamId!=="app-image-studio" && !voice && !deployment;
    VRouterI18n.bind($("modelCallPlacementName"),"textContent",()=>deployment
      ? model.execution_placement.node_name || model.execution_placement.node_id
      : placement ? (voice ? placement.node_id : this.studioPlacementName(placement)) : VRouterI18n.t("主节点"));
    const output = $("modelCallExamples");
    output.replaceChildren();
    if (examples.length) {
      const fields = document.createElement("p");
      fields.className = "hint";
      fields.textContent = VRouterI18n.t("模型、上游和节点参数已按当前选择生成。试跑可保留示例文本，正式调用时换成你的内容。只有看到 <vos-host> 时才需要将它连同尖括号换成 VOS 主机地址。接口和权限不变。");
      output.append(fields);
    }
    if (login && examples.length) examples.unshift(
      {title:VRouterI18n.t("交互登录") + " · POST /v1000/user/login", command:login},
      {title:VRouterI18n.t("脚本登录") + " · POST /v1000/user/login", command:scriptLogin}
    );
    for (const example of examples) {
      const section = document.createElement("section");
      const title = document.createElement("h4");
      title.textContent = example.title;
      const pre = document.createElement("pre");
      pre.textContent = example.command;
      const copy = document.createElement("button");
      copy.type = "button";
      copy.className = "btn";
      copy.textContent = VRouterI18n.t("复制");
      copy.onclick = () => this.copyText(example.command);
      title.append(copy);
      const help = document.createElement("p");
      help.className = "call-setup";
      help.textContent = VRouterI18n.t(example.command === login ? "交互登录｜整段照抄。出现 username 时输入 VOS 用户名，出现 password 时输入密码（不显示）。保留 $user、$pass 和 @-。"
        : example.command === scriptLogin ? "脚本登录｜在运行脚本的环境中设置两个变量。VOS_USERNAME 填 VOS 用户名，VOS_PASSWORD 由密钥管理工具注入登录密码。env. 表示读取环境变量，变量名不带这个前缀。命令里的 env.VOS_USERNAME 和 env.VOS_PASSWORD 原样保留。"
        : mode === "vos" ? "登录成功后在同一个 Bash 窗口运行。VOS_TOKEN 已自动填入，保留 $、花括号和 VOS_TLS[@]。"
        : mode === "key" ? "运行前设置 API_KEY，例如 export API_KEY='你的密钥'。只替换单引号里的“你的密钥”，填个人 Key 或当前模型的访问 Key。下方命令中的 API_KEY 和符号都保留。"
        : "由调用应用在容器环境中设置 ACCESS_TOKEN，值为上方说明的凭据。命令中保留 ACCESS_TOKEN 和所有符号，全程无需人工输入。");
      section.append(title, help, pre);
      const video = example.command.includes("/ml/video/structure");
      if (video || example.command.includes("--output speech.mp3") || /@(image[.]png|audio[.]wav)/.test(example.command)) {
        const note = document.createElement("p");
        note.className = "hint";
        note.textContent = VRouterI18n.t(video ? "把 asset_id 的 example 换成视频标识，把 video_path 的 /data/example.mp4 换成 ML Server 可读的数据目录内路径或可访问的视频 URL。" : example.command.includes("--output speech.mp3")
          ? "输出保存到当前目录的 speech.mp3，已有文件会被覆盖。"
          : "将 @ 后的文件名替换为本地文件路径，保留 @。");
        section.insertBefore(note, pre);
      }
      output.append(section);
    }
    $("modelCallName").textContent = [model.name || qualified, upstream?.name || model.upstream_name].filter(Boolean).join(" · ");
    $("modelCallDeclared").textContent = declared;
    VRouterI18n.bind($("modelCallAuthHint"), "textContent", () => VRouterI18n.t(mode === "vos"
      ? "先进入 Bash（fish、zsh 请先运行 bash），安装 jq 和 curl。已有 VOS_TOKEN 可直接执行模型命令。否则任选一种登录，命令原样复制。交互登录按提示输入账号和密码（不回显）。脚本登录由环境注入 VOS_USERNAME 和 VOS_PASSWORD。看到 VOS login OK 后在同一终端调用。自签名证书需先信任或设置 VOS_TLS=(--cacert /证书实际路径)。"
      : mode === "key"
      ? "将 API_KEY 设为个人 Key 或该模型的访问 Key。仅在可信局域网使用，无需登录 VOS。"
      : voice ? "此转写接口仅接受 VOS 用户令牌，请将其设为 ACCESS_TOKEN。"
      : "应用间非交互调用。在 VOS 容器网络中，由调用应用注入 ACCESS_TOKEN（VOS 用户令牌或已授权的网关 Key）。保留变量名，无需在终端登录。"));
    VRouterI18n.bind($("modelCallHint"), "textContent", () => VRouterI18n.t(voice
      ? "指定远端转写节点时，仅支持 VOS 用户令牌。"
      : "示例使用目录中的完整模型 ID，由网关选路。"));
    $("modelCallNoExample").hidden = examples.length > 0;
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

  budgetSummary(resources) {
    const r = resources || {};
    return [
      `${Number(r.cpu_millicores || 0)} mCPU`,
      `${Number(r.memory_mib || 0)} MiB`,
      Number(r.gpu_slots || 0) ? `${Number(r.gpu_slots)} GPU` : "",
      Number(r.gpu_memory_mib || 0) ? `${Number(r.gpu_memory_mib)} MiB ${VRouterI18n.t("显存")}` : "",
    ].filter(Boolean).join(" · ");
  },

  openBudgetDialog(qualified, upstreamId, policy=null) {
    const model = policy ? {id:policy.model_id,name:policy.model_id+" · "+policy.node_id} : this.state.models.find((item) => item.qualified === qualified && (!upstreamId || item.upstream_id === upstreamId));
    if (!model) return;
    const budget = policy || this.budgetFor(model);
    const generic = model.upstream_source !== "v-scheduler";
    const resources = budget?.resources || budget?.default_resources || {};
    const limits = budget?.limits || budget?.default_limits || {};
    this.budgetGeneric = generic ? { upstream_url: model.upstream_url } : null;
    this.budgetTarget = { qualified, upstreamId, policy };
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
    $("budgetError").textContent = "";
    try {
      const body=gatewayForm({
        operation:'budget',confirmed:$("budgetConfirm").checked,
        generic:Boolean(this.budgetGeneric),upstream_url:this.budgetGeneric?.upstream_url,
        form:readFields({model_id:'budgetModel',mode:'budgetMode',cpu_millicores:'budgetCpu',memory_mib:'budgetMemory',
          gpu_slots:'budgetGpuSlots',gpu_memory_mib:'budgetGpuMemory',max_tokens:'budgetMaxTokens',
          'options.num_ctx':'budgetNumCtx','options.num_predict':'budgetNumPredict','options.num_thread':'budgetNumThread',
          'options.num_batch':'budgetNumBatch','options.num_gpu':'budgetNumGpu'}),
      });
      if(this.budgetTarget?.policy) await this.writeDeployment(this.budgetTarget.policy,{resources:body.resources});
      else await this.api("POST", "/scheduler/api/v1/model-budgets/calibrate", body);
      $("budgetDialog").close();
      this.toast(body.mode === "direct" ? VRouterI18n.t("该模型已直接放行，不再参与调度准入") : VRouterI18n.t("模型预算已校准"));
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

  bindingNote(){
    const zh=VRouterI18n.locale.startsWith('zh');
    const notes={
      builtin_admin:['内置 admin 不能绑定 Console，也不能开启分享。请在 VOS 用户管理中为其他管理员绑定在线账号，再用该用户登录。已有分享仍可关闭。','The built-in admin cannot link Console or start sharing. Link a different administrator in VOS user management, then sign in as that user. You can still stop existing shares.'],
      unbound:['当前用户未绑定 Console。请在 VOS 用户管理中绑定在线账号，再刷新绑定。开启分享需要管理员权限。','No Console account linked. Link an online account in VOS user management, then refresh. Sharing requires administrator access.'],
      expired:['在线账号授权已过期。请在 VOS 重新登录在线账号，再刷新绑定。','Online authorization expired. Sign in again in VOS and refresh.'],
      admin_required:['已绑定。开启分享需要 VOS 管理员权限。','Account linked. Sharing requires VOS administrator access.'],
      bound:['已绑定。分享默认对设备的所有已绑定用户开放，可在 VOS 服务中限制访问范围。','Linked. All linked device users have access by default. Restrict access in VOS Services.'],
      unavailable:['无法核实当前用户的绑定，暂不能开启分享。请检查 VOS 登录状态并刷新绑定。','Unable to verify the account. Check your VOS session and refresh before sharing.']
    };
    return (notes[this.state.vosBinding?.status]||notes.unavailable)[zh?0:1];
  },
  async setVosShare(target, enabled) {
    if(enabled&&!this.state.vosBinding?.can_enable){this.toast(this.bindingNote());return;}
    const zh=VRouterI18n.locale.startsWith("zh");
    if(enabled&&!this.state.vosShares.some(s=>s.target===target&&s.enabled)&&!confirm(zh?
      "允许此设备有权限的绑定账户通过 Console 调用此模型？调用会消耗设备资源或上游额度。VOS 默认允许设备上的所有绑定账户，可在 VOS 服务中限制用户和组。":
      "Allow linked accounts to call this model through Console? Calls use device or provider quota. VOS allows all linked device accounts by default. Restrict users or groups in VOS Services."))return;
    try{
      this.shareSequence=(this.shareSequence||0)+1;
      await this.api("PUT","/api/v1/model-routing",{model_id:target,vos_shared:enabled});
      await this.refresh();
      this.openVosShare(target);
    }catch(e){this.toast(e.message);if(enabled)await this.refresh();}
  },
  openVosShare(target) {
    const dialog=$('vosShareDialog');
    dialog.dataset.target=target||'';
    this.renderVosShare();
    if(!dialog.open)dialog.showModal();
    clearTimeout(this.shareTimer);
    const poll=async (left)=>{
      if(!dialog.open||!left||!this.state.vosShares.some(s=> (!target||s.target===target)&&['pending','removing'].includes(s.status)))return;
      const seq=this.shareSequence;
      try{
        const result=await this.api('GET','/api/v1/models');
        if(seq!==this.shareSequence||!dialog.open)return;
        this.state.vosShares=result.vos_shares||[];
        this.renderVosShare();
      }catch{ /* Keep the retry controls available during reconnect. */ }
      if(seq===this.shareSequence)this.shareTimer=setTimeout(()=>poll(left-1),3000);
    };
    this.shareSequence=(this.shareSequence||0)+1;
    this.shareTimer=setTimeout(()=>poll(20),1500);
  },
  renderVosShare(){
    const zh=VRouterI18n.locale.startsWith('zh'), t=(cn,en)=>zh?cn:en;
    const dialog=$('vosShareDialog'), target=dialog.dataset.target;
    const list=(this.state.vosShares||[]).filter(s=>!target||s.target===target);
    const binding=this.state.vosBinding;
    const key=JSON.stringify([target,zh,list,binding]);
    if(dialog.dataset.rendered===key)return;
    dialog.dataset.rendered=key;
    const body=$('vosShareBody');body.replaceChildren();
    const add=(parent,tag,label,css='')=>{const el=document.createElement(tag);el.textContent=label;el.className=css;parent.append(el);return el;};
    const btn=(p,label,click)=>{const b=add(p,'button',label,'btn');b.type='button';b.onclick=click;};
    if(binding){
      add(body,'strong','VOS · '+binding.username+'  /  Console · '+(binding.account||'—'));
      add(body,'p',this.bindingNote(),'hint');
    }
    if(!list.length)add(body,'p',t('没有已分享的模型。','No shared models.'));
    for(const s of list){
      const box=add(body,'section','','vos-share-item');
      add(box,'strong',s.qualified);
      const active=s.status==='active';
      const status=s.status==='offline'?t('模型离线，恢复后自动重连','Offline. Sharing resumes when the model returns.'):active?t('已向 VOS 注册','Registered with VOS'):s.status==='pending'?t('等待 VOS 确认','Waiting for VOS'):s.status==='removing'?t('本机已关闭，正在注销','Blocked locally, unregistering'):t('注册失败，请核对 VOS 版本、权限及网络 ','Registration failed. Check VOS version, permissions and network ')+s.status;
      add(box,'div',s.name+' · '+status,'hint');
      if(!s.type)add(box,'p',t('自定义协议，可通过 Console 代理调用，聚合平台暂无对应类型。','Custom protocol. Use the Console proxy. No matching aggregation profile.'));
      const actions=add(box,'div','','vos-share-actions');
      if(s.enabled)btn(actions,t('关闭分享','Stop sharing'),()=>this.setVosShare(s.target,false));
      if(!active){btn(actions,t('刷新状态','Refresh status'),()=>this.refresh());if(s.enabled&&binding?.can_enable)btn(actions,t('重试','Retry'),()=>this.setVosShare(s.target,true));continue;}
      const link=(parent,text,path)=>{
        const a=add(parent,'a',text);
        a.href=path.startsWith('#')?'https://token.ictrek.com/'+path:'https://console.ictrek.com/console/'+path;
        a.target='_blank';a.rel='noopener noreferrer';
      };
      const examples=(box,rows)=>{
        for(const {path,file,command} of rows){
          const example=add(box,'details','','vos-share-example');
          example.open=path===rows[0].path;
          add(example,'summary',path==='/v1/models'?t('检查连接 · GET ','Test connection · GET ')+path:'POST '+path);
          if(file)add(example,'p',t('在当前目录准备文件 ','Place this file in the current directory · ')+file,'hint');
          btn(example,t('复制调用示例','Copy example'),()=>this.copyText(command));
          add(example,'pre',command);
        }
      };
      const mesh=meshExamples(s);
      const section=(label,open)=>{
        const panel=add(box,'details','','vos-call-method');
        panel.open=open;
        add(panel,'summary',label);
        return panel;
      };
      const primary=section(t('Token Mesh · 平台 API Key','Token Mesh · Platform API key'),true);
      const proxy=section(t('Console 公网代理 · 个人 PAT + 服务 Key','Console public proxy · Personal PAT + service key'),!mesh.length);
      const step=(title,desc,parent=proxy)=>{
        const row=add(parent,'div','','vos-share-step');
        add(row,'strong',title);add(row,'div',desc,'hint');
        return row;
      };
      if(mesh.length){
        const setup=step(t('1 · 启用设备模型','1 · Enable the device model'),t('用已绑定账号登录，在「模型广场 → 设备模型」按服务 ID 查找并启用。可直接用下方模型 ID，无需设置别名。','Sign in with the linked account. In Model Plaza → Device Models, find the service ID and enable it. An alias is optional.'),primary);
        add(setup,'code',s.service_id);
        link(setup,t('打开模型广场 ↗','Model Plaza ↗'),'#/plaza');
        const keys=step(t('2 · 创建平台 API Key','2 · Create a platform API key'),t('控制台 → API Key → 创建 Key。填写名称，模型白名单留空，否则设备模型会被拒绝（20912）。此 Key 可调用账号有权使用的其他模型，建议设置有效期和配额。创建后立即复制。','In Console → API Key, create a named key. Leave the model whitelist empty or device calls will fail (20912). The key can access other authorized models. Set an expiry and quota, then copy it immediately.'),primary);
        link(keys,t('管理 API Key ↗','Manage API keys ↗'),'#/console/keys');
        const test=step(t('3 · 测试与调用','3 · Test and call'),t('在「我的模型」核对调用 ID。示例使用默认 ID，若平台显示不同，请替换 model。在 Bash 中运行，按提示粘贴平台 Key。','Check the callable ID in My Models. Replace the default model ID if different. Run in Bash and paste the platform key when prompted.'),primary);
        add(test,'code',mesh[0].model);
        btn(test,t('复制模型 ID','Copy model ID'),()=>this.copyText(mesh[0].model));
        link(test,t('我的模型 ↗','My Models ↗'),'#/console/my-models');
        if(mesh.some(r=>['/v1/chat/completions','/v1/images/generations'].includes(r.path))){
          link(test,t('模型测试 ↗','Playground ↗'),'#/console/playground');
          add(test,'div',t('在线测试时选择本模型和平台 Key，发送消息或生成图片。请求计入所选 Key 用量。','Select this model and key to send a message or generate an image. Usage counts toward the selected key.'),'hint');
        }
        examples(primary,mesh);
      }else{
        add(primary,'p',t('当前协议暂无 Token Mesh 调用示例。请使用下方 Console 代理。','No Token Mesh example for this protocol. Use the Console proxy below.'),'hint');
      }
      step(t('1 · 公网代理','1 · Public proxy'),t('使用 https://proxy.ictrek.com:443。即使 Console 显示代理地址未配置，也可使用此地址。命令中的内部服务地址由代理解析。','Use https://proxy.ictrek.com:443 even if Console shows no proxy URL. The proxy resolves the internal service address.'));
      link(step(t('2 · 创建个人 PAT','2 · Create a personal PAT'),t('用已绑定且有访问权的账号登录 Console → 个人访问令牌 → 新建访问令牌。名称填 v-scheduler-test，权限保持 0 项，测试选 1 天。创建后立即复制令牌。无需资产管理权限或服务令牌。','Sign in with an authorized linked account. In Console → Personal access tokens, create v-scheduler-test. Leave all permissions unchecked and choose 1 day for testing. Copy the token immediately. No asset permissions or service token needed.')),t('打开个人访问令牌 ↗','Open personal access tokens ↗'),'profile/tokens');
      const service=step(t('3 · 获取服务 Key','3 · Get the service key'),t('在 Console → 服务中搜索下方服务 ID，点「详情」→「配置」，复制 api-key 的值，不含引号。','In Console → Services, search for this ID. Open Details → Configuration and copy the api-key value without quotes.'));
      link(service,t('打开服务列表 ↗','Open services ↗'),'services');
      add(service,'code',s.service_id);
      btn(service,t('复制服务 ID','Copy service ID'),()=>this.copyText(s.service_id));
      step(t('4 · 在终端运行','4 · Run in a terminal'),t('复制一条命令到 macOS 或 Linux 终端（Bash、支持 HTTPS 代理的 curl）。依次粘贴 PAT 和服务 Key，每次按回车，输入不回显。407 请检查 PAT，401 请重新获取服务 Key。','Paste one command into a macOS or Linux terminal with Bash and HTTPS proxy support in curl. Enter the PAT and service key in order, pressing Enter after each. Input stays hidden. For 407 check the PAT. For 401 retrieve the service key again.'));
      add(proxy,'p','model = '+s.model+' · '+(s.protocols.join(', ')||'HTTP'));
      examples(proxy,shareExamples(s));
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
    const restored = this.budgetTarget.policy ? await this.deploymentRestore(this.budgetTarget.policy.executor_id) : await this.restoreBudget(this.budgetTarget.qualified, this.budgetTarget.upstreamId);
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
    this.modelEditMetadataBaseline = [$("modelEditKind").value, readChoices($("modelEditCapabilities")), readChoices($("modelEditEndpoints"))];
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
      const visibility = $("modelEditVisibility");
      const reasoning = $("modelEditReasoning");
      const kind = $("modelEditKind");
      const payload=gatewayForm({
        operation:'model_patch',model:$("modelEditQualified").value,upstream_id:$("modelEditUpstream").value,
        domains:readChoices($("modelEditDomains")),deployment:kind.disabled,baseline:this.modelEditMetadataBaseline,
        metadata:[kind.value,readChoices($("modelEditCapabilities")),readChoices($("modelEditEndpoints"))],
        visibility:{value:visibility.value,original:visibility.dataset.original,disabled:visibility.disabled},
        reasoning:{value:reasoning.value,original:reasoning.dataset.original},
      });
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
    const upstreams=this.state.upstreams.map(upstream=>({...upstream,circuit_display:circuitTime(upstream)}));
    const labels=Object.fromEntries(catalogLabels.map(label=>[label,VRouterI18n.t(label)]));
    $('upstreamsTable').innerHTML=catalogOperation(JSON.stringify({operation:'upstreams',upstreams,labels})).html;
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
    $("pgEditLabel").hidden = endpoint?.id !== "edits";
    if ($("pgEditLabel").hidden) $("pgEditFiles").value = "";
    $("pgEditHint").textContent=VRouterI18n.t("请选择参考图（可多选），输入编辑要求后发送");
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
    const ids = this.state.playgroundRoutes?.[value]?.[endpoint.id] || [];
    return ids.map(id => id === 'auto' ? AUTO_ROUTE : this.state.playgroundUpstreams.get(id)).filter(Boolean);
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
      ? VRouterI18n.t("该上游由 V-Scheduler 或应用托管；直接放行仅跳过网关层预算与并发限制，应用内部本地推理准入仍受设备内存余量保护，仅管理员可设置。")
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
      const payload=gatewayForm({operation:'routing',...readFields({weight:'routingWeight',max_inflight:'routingMax'}),
        disabled:$("routingDisabled").checked,direct:$("routingDirect").checked});
      await this.api("PUT", "/api/v1/upstreams/" + encodeURIComponent($("routingId").value) + "/routing",payload);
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
    const form = readFields({
      service_id:'regServiceId', name:'regName', visibility:'regVisibility', protocol:'regProtocol',
      base_url:'regBaseURL', api_key:'regAPIKey', auth_mode:'regAuthMode',
      heartbeat_timeout_seconds:'regTTL', scheduler:'regScheduler', mode:'regMode', model:'regModel',
      model_kind:'regModelKind',
    });
    Object.assign(form,{domains:readChoices($('regDomains')),endpoints:this.listFromInput('regEndpoints'),
      capabilities:this.listFromInput('regCapabilities')});
    return gatewayForm({operation:'registration',form,administrator:this.state.status?.is_admin===true});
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
    const protocol=$("ufProtocol").value;
    const previous=preserve?[...this.readModelRows().values()]:[];
    const draft=formView(JSON.stringify({
      operation:'models',models,previous,preserve,protocol,capabilities:CAPABILITIES,endpoints:ENDPOINTS,
      labels:formLabels([...CAPABILITIES.map(([,label])=>label),...ENDPOINTS.map(([,label])=>label),
        ...kindLabels,'模型类型','模型能力','支持接口']),
    }));
    this.modelChoices=draft.models;
    this.modelChoicesLoaded=loaded;
    $("ufModels").innerHTML=draft.html;
    $("ufModelsField").hidden = this.singleModelAddition || $("ufProtocol").value === "async_task" || !this.modelChoices.length;
    this.updateUpstreamModelsHint();
  },
  readModelRows() {
    const current = Array.from($("ufModels").querySelectorAll(".model-choice"),row=>({
      id:row.dataset.model,
      selected:row.querySelector('input[data-model-select]')?.checked===true,
      kind:row.querySelector(".uf-model-kind")?.value||"",
      capabilities:readChoices(row.querySelector(".uf-model-caps")),
      endpoints:readChoices(row.querySelector(".uf-model-endpoints")),
    }));
    const rows=formsOperation(JSON.stringify({operation:'model_rows',current,original:this.modelChoices}));
    return new Map(rows.map(row=>[row.id,row]));
  },
  upstreamModelSelection() {
    return [...$("ufModels").querySelectorAll('input[data-model-select]:checked')].map(el=>el.value);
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
    select.innerHTML = formView(JSON.stringify({
      operation:'providers',providers:providerPresets,register:select.id==='regPreset',
      custom:VRouterI18n.t("自定义（手动填写）"),native:VRouterI18n.t('原生 Provider'),
    }));
  },
  applyProviderPreset(preset, fields) {
    if (!preset) return;
    $(fields.name).value = preset.name;
    $(fields.base).value = preset.base;
    $(fields.base).placeholder = preset.requiresGateway ? VRouterI18n.t('已授权的兼容网关地址') : preset.base;
    const note = $(fields.name === 'ufName' ? 'ufProviderNote' : 'regProviderNote');
    VRouterI18n.bind(note,'textContent',()=>VRouterI18n.t(preset.dshIds?.includes('qwen-token-plan-cn') || preset.id === 'qwen-token-plan-cn' ? '选择中国内地 Token Plan，填写套餐专用 Key。图片模型的联通测试会生成一张图片并消耗额度。千问 2.0 系列需要团队版。' : preset.hint || '填写 Key 后测试并选择模型；模型版本和权限以上游实际返回为准。'));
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
    const preset = providerPresets.find((p) => p.id === $("ufPreset").value);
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
    const selected = providerPresets.find((p) => p.id === $("regPreset").value);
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
    const form=readFields({
      id:'ufId', kind:'ufKind', name:'ufName', base_url:'ufBaseURL', api_key:'ufAPIKey', protocol:'ufProtocol',
      visibility:'ufVisibility', test_model:'ufTestModel', auth_mode:'ufAuthMode',
      native_provider:'ufNativeProvider', native_credentials:'ufNativeCredential',
    });
    Object.assign(form,{provider:this.catalogProviderId||'',allow_probe_failure:$('ufAllowProbeFailure').checked,
      domains:readChoices($('ufDomains'))});
    const async_task=form.protocol==='async_task'?readFields({
      model:'ufAsyncModel', create_path:'ufAsyncCreatePath', query_path:'ufAsyncQueryPath',
      query_task_param:'ufAsyncQueryParam', task_id_path:'ufAsyncTaskIDPath', status_path:'ufAsyncStatusPath',
      result_path:'ufAsyncResultPath', result_json_path:'ufAsyncResultJSONPath', input_path:'ufAsyncInputPath',
      success_states:'ufAsyncSuccessStates', failure_states:'ufAsyncFailureStates', default_input:'ufAsyncDefaultInput',
      poll_interval_ms:'ufAsyncPollMS', timeout_seconds:'ufAsyncTimeout',
    }):undefined;
    return gatewayForm({operation:'upstream',form,async_task,
      single_model_addition:Boolean(this.singleModelAddition),model_choices_loaded:Boolean(this.modelChoicesLoaded),
      model_choices:this.modelChoices,models:[...this.readModelRows().values()],
      single:{kind:$('ufSingleKind').value,capabilities:readChoices($('ufSingleCapabilities')),
        endpoints:readChoices($('ufSingleEndpoints')),reasoning:$('ufSingleReasoning').value},
    });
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
    let doc, spec;
    try {
      const [description, contract] = await Promise.all([
        this.api("GET", `/api/v1/apidoc?lang=${lang}`),
        this.api("GET", `/api/v1/openapi.json?lang=${lang}`),
      ]);
      if (request !== this.apiDocRequest) return;
      doc = description;
      spec = contract;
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

    const html=docsOperation(JSON.stringify({
      doc,spec,language:lang,lan:lanBaseURL(doc.base_urls||{}),
      labels:Object.fromEntries(docsLabels.map(label=>[label,VRouterI18n.t(label)])),
    }));
    for (const [id,key,property] of [
      ['apidocIntro','intro','innerHTML'],['apidocIdentity','identity','innerHTML'],
      ['apidocGroups','groups','innerHTML'],['providerIntegrationGuide','provider','textContent'],
      ['serviceHeartbeatGuide','heartbeat','textContent'],
    ]) VRouterI18n.bind($(id),property,()=>html[key]);
  },

  async downloadOpenAPI() {
    try {
      const lang = VRouterI18n.locale.startsWith("zh") ? "zh-CN" : "en";
      const doc = await this.api("GET", `/api/v1/openapi.json?lang=${lang}`);
      const url = URL.createObjectURL(new Blob([JSON.stringify(doc,null,2)],{type:"application/json"}));
      const a=document.createElement("a"); a.href=url; a.download="v-scheduler-openapi.json"; a.click(); setTimeout(()=>URL.revokeObjectURL(url),1000);
    } catch(err) {if(isSessionError(err)){recordDiagnostic("AUTH_REQUEST_REJECTED","gateway_request");this.showError("");return;}this.toast(err.message);}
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
    const refs = endpoint.id === "edits" ? Array.from($("pgEditFiles").files) : [];
    if (endpoint.id === "edits" && !refs.length) return this.toast(VRouterI18n.t("请选择参考图（可多选），输入编辑要求后发送"));
    if (refs.length) $("pgEditFiles").value="";
    input.value = "";
    this.pgAppend("user", text);
    const out = this.pgAppend("assistant", "…");
    const controller = new AbortController();
    this.pgRequest = controller;
    const timeout = new AbortController();
    const deadline = setTimeout(() => timeout.abort(), ["images","edits"].includes(endpoint.id) ? 310000 : 180000);
    const upstreams = this.state.upstreams.slice();
    let selected = pinned === 'auto' ? undefined : upstreams.find(u => u.id === pinned);
    let upstreamResponded = false;
    let resolvedModel = native;
    let scope;
    const save = result => rememberModelTest(scope, selected?.id, resolvedModel, result, selected?.base_url);
    const failure = (result, detail) => {
      headersReceived = true;
      $("pgMeta").textContent = "";
      save(result);
      out.remove();
      this.showTestFailure(selected, result, detail);
    };
    const queueId = crypto.randomUUID();
    this.pgQueueId = queueId;
    VRouterI18n.bind($("pgSend"), "textContent", () => VRouterI18n.t("停止"));
    const stream = endpoint.stream && $("pgStream").checked;
    const started = performance.now();
    let firstToken = null;
    let phase = "等待服务响应";
    let queuePoll = false;
    let headersReceived = false;
    let queuePosition = null;
    let queueReason = "";
    let reasoningLength = 0;
    let answer = "";
    const showProgress = () => {
      const status=playground({operation:'progress',label:VRouterI18n.t(phase),position:queuePosition,
        elapsed:performance.now()-started,reasoning:reasoningLength,reasoning_label:VRouterI18n.t("思考字符"),
      });
      const progress = queuePosition && queueReason ? status + " · " + queueReason : status;
      $("pgMeta").textContent = progress;
      if (!answer) out.textContent = progress;
    };
    showProgress();
    const progressTimer = setInterval(() => {
      showProgress();
      if(queuePoll||controller.signal.aborted||timeout.signal.aborted||headersReceived)return;
      queuePoll=true;
      void this.api('GET','/api/v1/inference-queue').then(data=>{
        if(controller.signal.aborted||headersReceived||this.pgQueueId!==queueId)return;
        const entry=data.items.find(item=>item.request_id===queueId);
        queuePosition=entry?.position??null;
        phase = entry ? "排队中" : "等待服务响应";
        queueReason = entry?.reason || "";
        showProgress();
      }).catch(()=>{}).finally(()=>{queuePoll=false});
    }, 1000);
    try {
      const headers = await this.authHeaders();
      // Resolve identity using exactly the credentials the gateway trial will use.
      const identity = await fetch(API + '/api/v1/auth/me', {headers, signal:AbortSignal.any([controller.signal, timeout.signal])})
        .then(res => res.ok ? res.json() : null).catch(() => null);
      scope = modelTestScope(API, identity);
      const selectedUpstream = this.state.upstreams.find(u => u.id === pinned);
      const request = playground({
        operation: 'request', endpoint: endpoint.id, model, text, stream,
        qualified:model,upstream:pinned,queue_id:queueId,priority:$("pgPriority").value,
        preemptible:$("pgPreemptible").checked,allow_preemption:$("pgAllowPreemption").checked,force:$("pgForceAdmission").checked,
        deployment: placement?.deployment_id,
        local_ollama: model !== "auto" && selectedUpstream?.source === "v-scheduler" && selectedUpstream.protocol === "ollama",
      });
      if (request.error) throw new Error(request.error);
      const requestHeaders = new Headers({...headers,...request.headers});
      let body = JSON.stringify(request.body);
      if (refs.length) {
        body = new FormData();
        body.append("model",model);
        body.append("prompt",text);
        refs.forEach(file=>body.append("image", file));
        requestHeaders.delete("Content-Type");
      }
      const res = await fetch(API + "/v1" + endpoint.path, {
        method: "POST",
        headers:requestHeaders, body,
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
        const code = String(payload?.error?.code || payload?.code || "");
        const requestId = res.headers.get("X-Request-ID") || payload?.request_id;
        const hint = {
          SCHEDULER_BINDING_MISSING:"缺少资源绑定，未排队。请检查执行节点是否在线、资源是否足够，以及模型是否已绑定执行器。",
          SCHEDULER_BINDING_INVALID:"资源绑定无效，未排队。请管理员核对上游地址并重新绑定。",
          MODEL_BINDING_PENDING:"模型资源尚未就绪，未排队。请等待自动发现并检查节点容量。",
          MODEL_RESOURCE_POLICY_NOT_APPROVED:"模型资源策略未获批，未排队。请管理员检查模型预算。",
          QUEUE_TIMEOUT:"排队超时，未开始推理。请稍后重试。",
          QUEUE_FULL:"队列已满，未排队。请稍后重试。",
          WAIT_MEMORY_HEADROOM:"可用内存不足，请卸载空闲模型或选择更小的模型配置",
        }[code];
        const reason = payload?.error?.message || payload?.msg || payload?.detail;
        failure(result, [
          [model, "HTTP " + res.status, code].filter(Boolean).join(" · "),
          hint ? VRouterI18n.t(hint) : "",
          typeof reason === "string" ? reason.slice(0, 1200) : "",
          requestId ? "X-Request-ID: " + requestId : "",
        ].filter(Boolean));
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
          if (!playground({operation:'image_job_id',job_id:jobId})) {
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
          answer = playground({operation:'response', endpoint:endpoint.id, data, labels:{
            vector:VRouterI18n.t("向量"), entries:VRouterI18n.t("条"), dimension:VRouterI18n.t("维度"),
          }}).text;
        }
        out.textContent = answer;
        if (["images","edits"].includes(endpoint.id) && Array.isArray(data.data)) {
          const urls=data.data.map(item=>item?.url).filter(url=>typeof url==="string" && /^https?:\/\//i.test(url));
          if (urls.length) {
            out.textContent="";
            urls.forEach((url,i)=>{
              const link=document.createElement("a");
              link.href=url;link.rel="noopener noreferrer";link.target="_blank";
              link.textContent=VRouterI18n.t("打开图片")+" "+(i+1);
              out.append(link,document.createElement("br"));
            });
          }
        }
      } else {
        const reader = res.body.getReader();
        const decoder = new TextDecoder();
        let pending = "";
        for (;;) {
          const { done, value } = await reader.read();
          const result = playground({
            operation:'stream_step', endpoint:endpoint.id, done, phase, reasoning:reasoningLength,
            buffer:pending + (done ? decoder.decode() : decoder.decode(value, {stream:true})),
          });
          pending = result.pending;
          const changed = phase !== result.phase || reasoningLength !== result.reasoning;
          reasoningLength = result.reasoning;
          phase = result.phase;
          if (result.text) {
            if (firstToken === null) firstToken = performance.now() - started;
            answer += result.text;
            out.textContent = answer;
            $("pgChat").scrollTop = $("pgChat").scrollHeight;
          }
          if (changed || result.text) showProgress();
          if (result.failure?.invalid) throw new Error(VRouterI18n.t("流式响应包含无效数据"));
          if (result.failure) throw Object.assign(new Error(result.failure.message), {code:result.failure.code});
          if (done) break;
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

};

// ---------- helpers ----------
function readFields(fields) {
  return Object.fromEntries(Object.entries(fields).map(([key,id])=>[key,$(id).value]));
}
function gatewayForm(input) {
  const result=formsOperation(JSON.stringify(input));
  if(result.error)throw new Error(VRouterI18n.t(result.error));
  return result.body;
}
function jsArg(value) { return esc(JSON.stringify(value ?? '')); }
const kindLabels = ["自动（按接口/能力推断）","对话","Embedding","由上游决定"];
function formLabels(keys) {
  return Object.fromEntries(keys.map(key=>[key,VRouterI18n.t(key)]));
}
function choiceMarkup(options, values = []) {
  return formView(JSON.stringify({operation:'choices',options,values,labels:formLabels(options.map(([,label])=>label))}));
}
function setChoices(element, options, values) { element.innerHTML = choiceMarkup(options, values); }
function readChoices(element) { return [...(element?.querySelectorAll('input[type="checkbox"]:checked') || [])].map(input => input.value); }
function splitList(value) {
  return String(value ?? "").split(/[\n,， ]+/).map((s) => s.trim()).filter(Boolean);
}
function modelKindOptions(kind) {
  return formView(JSON.stringify({operation:'kinds',kind,labels:formLabels(kindLabels)}));
}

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
return { started, updatePrivileges: () => app.renderUser(app.state.status), select: tab => app.switchTab(tab), updateLocale: () => { i18n.apply(); localeChanged(); }, dispose: () => { app.disposed=true;clearTimeout(app.catalogRetry);root.removeEventListener('pointerdown',interacting);root.removeEventListener('scroll',interacting,true);clearTimeout(app.apiDocRetry);app.pgStop(); clearInterval(app.state.timer); if(window.app===app)delete window.app; } };

}
