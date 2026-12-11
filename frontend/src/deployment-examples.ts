import weightTransferGuide from '../../docs/model-weight-transfer.md?url'
import {browserOperation, loadBrowserRust} from './gateway/playground-stream.js'

export function mountDeploymentExamples(host: HTMLElement, t: (text: string) => string, onlyTransfer: boolean) {
 let active = true
 void loadBrowserRust().then(instance => {
  if (!active) return
  const labels = {
   heading:t('应用后端镜像准备和部署示例'),
   preparation:t('应用为不同 Profile 发布自己的镜像标签，按目标节点架构和加速器构建。后端在容器内监听 0.0.0.0:8080；使用不同端口时，在部署请求里填写实际端口。'),
   platform:t('镜像平台'),example:t('示例镜像'),
   registered:t('已登记的计算节点对所有已认证的 VOS 应用可见。应用在已安装的 Compose 中声明各 Profile 的发布镜像，部署时直接选择匹配的节点。'),
   catalog:t('应用发布镜像清单示例'),
   deploy:t('应用向 POST /backend-deployments 发送所选镜像和参数，轮询 GET /backend-deployments/{id}。状态为 running 时使用 endpoint。集群路径需要已登记的受信 VOS 集群成员，SSH 路径需要已保存的 SSH 连接。'),
   ssh:t('部署到 SSH 节点'),cluster:t('部署到其他 VOS 集群成员'),
   configuration:t('后端镜像把 V_SCHEDULER_BACKEND_CONFIG_B64 解码为 UTF-8 JSON，再读取 workers、batch_size 等自己的配置。CPU 和内存字段限制容器使用量。应用凭据通过各自的机密配置渠道管理。'),
   transfer:t('跨节点模型权重传输'),
   nfs:t('开启 NFS 的 SSH 节点会把主节点权重只读挂到应用后端的 /modelhub-shared。应用可直接使用共享文件。支持部署通道的 worker 也可按模型 ID 从 NFS 或目标 Model Hub 生成清单。'),
   fallback:t('应用先探测目标节点的只读 Model Hub。共享不可用时，从主应用通过 Scheduler 部署通道按字节偏移续传权重；目标 worker 校验 SHA-256 后使用自己的持久卷。'),
   download:t('下载权重传输规范'),
  }
  const render = browserOperation(instance, 'deployment_examples')
  host.innerHTML = render(JSON.stringify({labels, onlyTransfer, guide:weightTransferGuide})) as string
 }).catch(() => {
  if (active) host.textContent = t('加载失败')
 })
 return () => {
  active = false
  host.replaceChildren()
 }
}
