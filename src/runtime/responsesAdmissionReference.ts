// Reference implementation for source checkouts that do not load a packaged addon.
import { z } from 'zod';
import { canonicalMathJson } from '../math/mathRuntimeIo';

let schema: ReturnType<typeof requestSchema> | undefined;

// Zod visits array elements even after a length check has failed. Bound the
// parsed JSON before validating unions or reading arbitrary tool schemas.
export function isBoundedResponsesRequest(body: unknown): boolean {
  let remaining = 65_536;
  const visit = (value: unknown, depth: number): boolean => {
    if (--remaining < 0 || depth > 224) return false;
    if (typeof value === 'number') return Number.isFinite(value);
    if (!value || typeof value !== 'object') return true;
    if (Array.isArray(value)) {
      if (value.length > 8192) return false;
      for (const item of value) if (!visit(item, depth + 1)) return false;
    } else {
      const object = value as Record<string, unknown>;
      for (const key in object) {
        if (Object.hasOwn(object, key) && (key === '__proto__' || !visit(object[key], depth + 1))) return false;
      }
    }
    return true;
  };
  return visit(body, 0);
}

function requestSchema() {
  // Admit the native stateless Codex Responses dialect, without translating it. Unknown
  // fields/types fail closed: a role capability must not become a stored-response/file,
  // saved-prompt, conversation, hosted tool, or arbitrary remote-resource capability.
  const toolName = z.string().regex(/^[A-Za-z0-9_.-]{1,128}$/u);
  const inlineId = z.string().min(1).nullable().optional();
  const itemStatus = z.enum(['in_progress', 'completed', 'incomplete']).nullable().optional();
  const textPart = z.union([
    z.object({ type: z.literal('input_text'), text: z.string() }).strict(),
    z
      .object({
        type: z.literal('output_text'),
        text: z.string(),
        annotations: z.array(z.never()).optional(),
        logprobs: z.array(z.never()).optional(),
      })
      .strict(),
  ]);
  const inlineContent = z.union([z.string(), z.array(textPart)]);
  const clientTool = z.union([
    z
      .object({
        type: z.literal('function'),
        name: toolName,
        description: z.string().optional(),
        parameters: z.record(z.unknown()),
        strict: z.boolean().nullable().optional(),
      })
      .strict(),
    z
      .object({
        type: z.literal('custom'),
        name: toolName,
        description: z.string().optional(),
        format: z
          .union([
            z.object({ type: z.literal('text') }).strict(),
            z.object({ type: z.literal('grammar'), syntax: z.literal('lark'), definition: z.string() }).strict(),
          ])
          .optional(),
      })
      .strict(),
  ]);
  // Native Codex declares local tool namespaces either at the request root or inline.
  // They contain only the same client-executed tools and grant no remote capability.
  const inlineTool = z
    .object({
      type: z.literal('namespace'),
      name: toolName,
      description: z.string().optional(),
      tools: z.array(clientTool),
    })
    .strict();
  const inlineInputItem = z.union([
    z
      .object({
        type: z.literal('message').optional(),
        id: inlineId,
        role: z.enum(['system', 'developer', 'user', 'assistant']),
        content: inlineContent,
        status: itemStatus,
        phase: z.enum(['commentary', 'final_answer']).nullable().optional(),
      })
      .strict(),
    z
      .object({
        type: z.literal('reasoning'),
        id: inlineId,
        status: itemStatus,
        summary: z.array(z.object({ type: z.literal('summary_text'), text: z.string() }).strict()),
        content: z
          .array(z.object({ type: z.literal('reasoning_text'), text: z.string() }).strict())
          .nullable()
          .optional(),
        encrypted_content: z.string().nullable().optional(),
      })
      .strict(),
    z
      .object({
        type: z.literal('function_call'),
        id: inlineId,
        status: itemStatus,
        call_id: z.string().min(1),
        name: toolName,
        namespace: toolName.optional(),
        arguments: z.string(),
      })
      .strict(),
    z
      .object({
        type: z.literal('custom_tool_call'),
        id: inlineId,
        status: itemStatus,
        call_id: z.string().min(1),
        name: toolName,
        namespace: toolName.optional(),
        input: z.string(),
      })
      .strict(),
    z
      .object({
        type: z.literal('function_call_output'),
        id: inlineId,
        status: itemStatus,
        call_id: z.string().min(1),
        output: inlineContent,
      })
      .strict(),
    z
      .object({
        type: z.literal('custom_tool_call_output'),
        id: inlineId,
        status: itemStatus,
        call_id: z.string().min(1),
        output: inlineContent,
      })
      .strict(),
    z
      .object({
        type: z.literal('agent_message'),
        id: inlineId,
        author: z.string().min(1),
        recipient: z.string().min(1),
        content: z.array(
          z.union([
            z.object({ type: z.literal('input_text'), text: z.string() }).strict(),
            z.object({ type: z.literal('encrypted_content'), encrypted_content: z.string() }).strict(),
          ]),
        ),
      })
      .strict(),
    z
      .object({
        type: z.literal('additional_tools'),
        id: inlineId,
        role: z.literal('developer'),
        tools: z.array(inlineTool),
      })
      .strict(),
  ]);
  const selectedTool = z.object({ type: z.enum(['function', 'custom']), name: toolName }).strict();
  return z
    .object({
      model: z.string(),
      input: z.union([z.string(), z.array(inlineInputItem)]),
      instructions: z.string().nullable().optional(),
      stream: z.boolean().optional(),
      store: z.literal(false),
      reasoning: z
        .object({
          effort: z.enum(['low', 'medium', 'high', 'xhigh', 'max']),
          summary: z.enum(['auto', 'concise', 'detailed', 'none']).nullable().optional(),
          context: z.literal('all_turns').optional(),
        })
        .strict(),
      tools: z.array(z.union([clientTool, inlineTool])).optional(),
      tool_choice: z.union([z.enum(['auto', 'none', 'required']), selectedTool]).optional(),
      parallel_tool_calls: z.boolean().optional(),
      text: z
        .object({
          verbosity: z.enum(['low', 'medium', 'high']).optional(),
          format: z
            .union([
              z.object({ type: z.literal('text') }).strict(),
              z
                .object({
                  type: z.literal('json_schema'),
                  name: z.string(),
                  strict: z.boolean(),
                  schema: z.record(z.unknown()),
                })
                .strict(),
            ])
            .optional(),
        })
        .strict()
        .optional(),
      include: z.array(z.literal('reasoning.encrypted_content')).optional(),
      previous_response_id: z.null().optional(),
      conversation: z.null().optional(),
      max_output_tokens: z.number().int().positive().max(Number.MAX_SAFE_INTEGER).optional(),
      temperature: z.number().min(0).max(2).optional(),
      top_p: z.number().min(0).max(1).optional(),
      truncation: z.literal('disabled').optional(),
      prompt_cache_key: z.string().optional(),
      service_tier: z.enum(['auto', 'default', 'flex', 'priority']).optional(),
      metadata: z.record(z.string()).optional(),
      client_metadata: z.record(z.string()).optional(),
    })
    .strict();
}

export function referenceResponsesAdmission(
  body: Record<string, unknown>,
  model: string,
  effort: string,
  outputSchema?: Record<string, unknown>,
): Record<string, unknown> | string {
  if (body.model !== model) return 'relay_model_mismatch';
  const reasoning = body.reasoning as Record<string, unknown> | undefined;
  if (!reasoning || typeof reasoning !== 'object' || Array.isArray(reasoning) || reasoning.effort !== effort)
    return 'relay_effort_mismatch';
  if (!isBoundedResponsesRequest(body)) return 'unsupported_responses_request';
  const parsed = (schema ??= requestSchema()).safeParse(body);
  if (!parsed.success) return 'unsupported_responses_request';
  const request = parsed.data;
  const format = request.text?.format;
  if (outputSchema) {
    if (
      format?.type !== 'json_schema' ||
      format.name !== 'codex_output_schema' ||
      !format.strict ||
      canonicalMathJson(format.schema) !== canonicalMathJson(outputSchema)
    )
      return 'relay_output_schema_mismatch';
  } else if (format?.type === 'json_schema') return 'unsupported_responses_request';
  const tools = new Map<string, string>();
  const declarations = [
    ...(request.tools ?? []),
    ...(typeof request.input === 'string'
      ? []
      : request.input.flatMap(item => (item.type === 'additional_tools' ? item.tools : []))),
  ];
  for (const declaration of declarations) {
    const members =
      declaration.type === 'namespace'
        ? declaration.tools.map(tool => ({
            name: declaration.name + '.' + tool.name,
            type: tool.type,
          }))
        : [declaration];
    for (const tool of members) {
      if (tools.has(tool.name)) return 'duplicate_tool_name';
      tools.set(tool.name, tool.type);
    }
  }
  const choice = request.tool_choice;
  if ((choice === 'required' && !tools.size) || (typeof choice === 'object' && tools.get(choice.name) !== choice.type))
    return 'unknown_tool_choice';
  return request;
}

export function referenceResponsesAdmissionError(
  body: Record<string, unknown>,
  model: string,
  effort: string,
  outputSchema?: Record<string, unknown>,
): string | undefined {
  const result = referenceResponsesAdmission(body, model, effort, outputSchema);
  return typeof result === 'string' ? result : undefined;
}
