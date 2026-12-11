import {browserOperation} from './playground-stream.js';

// Public metadata only: credentials remain in the existing server-side upstream store.
export const CAPABILITIES = [
  ['chat', '对话'], ['completion', '文本生成'], ['vision', '图片理解'],
  ['tools', '工具调用'], ['thinking', '推理'], ['embedding', 'Embedding'],
  ['image_embedding', '图片向量'], ['rerank', '重排序（Rerank）'],
  ['image_generation', '图片生成'], ['image_edit', '图片编辑'],
  ['image_variation', '图片变体'], ['video_generation', '视频生成'],
  ['asr', '语音识别'], ['tts', '语音合成'], ['translation', '翻译'],
  ['moderation', '内容审核'], ['face_recognition', '人脸识别'],
  ['person_reid', '行人重识别'], ['ocr', '文字识别'],
  ['video_structure', '视频结构化'], ['decision', '结构化决策'],
];
export const ENDPOINTS = [
  'chat_completions', 'responses', 'messages', 'completions', 'embeddings', 'rerank',
  'images/generations', 'images/edits', 'images/variations', 'videos/generations',
  'audio/transcriptions', 'audio/translations', 'audio/speech', 'moderations',
  'ml/predictions', 'ml/video/structure', 'ocr', 'systemone', 'decisions',
].map(id => [id, id]);

export {PROVIDER_PRESETS,replaceProviderCatalog} from './model-provider-presets.js';

export function modelOptions(instance) {
  const execute = browserOperation(instance, 'model_options');
  const run = request => execute(JSON.stringify(request));
  return {
    effectiveMetadata(model = {}, protocol = 'openai') {
      return run({operation:'metadata', model, protocol});
    },
    validateProviderAddress(address) {
      const result = run({operation:'provider_address', address});
      if (result?.error) throw new Error(result.error);
    },
    systemOneRequest(model, text) {
      const result = run({operation:'system_one', model, text});
      if (result?.error) throw new Error(result.error);
      return result.body;
    },
  };
}
