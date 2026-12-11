export type ContractSchema = Record<string, unknown>
type SchemaRow = {path: string; required: boolean; type: string; description: string}
interface ApiContractRenderer {
  resolveSchema(spec: ContractSchema, value: unknown): ContractSchema
  schemaRows(spec: ContractSchema, value: unknown): SchemaRow[]
  operation(spec: ContractSchema, operation: ContractSchema, language?: string): string
  paths(spec: ContractSchema, language?: string): Record<string, Record<string, string>>
}
export function apiContractRenderer(instance: WebAssembly.Instance): ApiContractRenderer
export function loadApiContractRenderer(): Promise<ApiContractRenderer>
