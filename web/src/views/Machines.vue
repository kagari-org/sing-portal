<script setup lang="ts">
import { computed, h, onMounted, ref } from 'vue'
import {
  NButton,
  NCard,
  NDataTable,
  NPopconfirm,
  NSelect,
  NSpace,
  NSwitch,
  NTag,
  NText,
  useMessage,
  type DataTableColumns,
} from 'naive-ui'
import { api, formatLatency, formatTimestamp, type Machine } from '../api'
import { useIsCompact } from '../composables/useMediaQuery'
import { usePortalStore } from '../stores/portal'

const store = usePortalStore()
const isCompact = useIsCompact()
const message = useMessage()
const busy = ref<string | null>(null)
const latency = ref<Record<string, number | null>>({})

const selectionOptions = computed(() => [
  { label: 's_auto (fallback)', value: 's_auto' },
  { label: 's_direct (direct)', value: 's_direct' },
  ...store.outboundTags().map((tag) => ({ label: tag, value: tag })),
])

function shortRevision(revision: string | null | undefined): string {
  if (!revision) return '—'
  if (revision.length <= 18) return revision
  return `${revision.slice(0, 18)}…`
}

function formatScore(score: number | null | undefined): string {
  if (score === null || score === undefined) return '—'
  return score.toFixed(1)
}

const columns = computed<DataTableColumns<Machine>>(() => [
  { title: 'Machine', key: 'name', width: 110 },
  {
    title: 'Clash API',
    key: 'address',
    width: 150,
    render: (row) => h(NText, { code: true }, { default: () => row.address }),
  },
  {
    title: 'Reachable',
    key: 'reachable',
    width: 110,
    render: (row) =>
      h(NTag, { type: row.reachable ? 'success' : 'error', size: 'small' }, {
        default: () => (row.reachable ? row.version ?? 'online' : 'unreachable'),
      }),
  },
  {
    title: 'Auto',
    key: 'mode',
    width: 80,
    render: (row) =>
      h(NSwitch, {
        value: row.mode === 'auto',
        onUpdateValue: (value: boolean) => {
          if (value !== (row.mode === 'auto')) setMode(row, value)
        },
      }),
  },
  {
    title: 'Auto measure',
    key: 'autoMeasure',
    width: 130,
    render: (row) =>
      h(
        NTag,
        { size: 'small', type: row.autoMeasure ? 'default' : 'warning' },
        { default: () => (row.autoMeasure ? 'scheduled' : 'manual only') },
      ),
  },
  {
    title: 'Egress',
    key: 'selection',
    width: 240,
    render: (row) =>
      h(NSelect, {
        value: row.selection,
        options: selectionOptions.value,
        size: 'small',
        filterable: true,
        disabled: row.mode === 'auto',
        onUpdateValue: (value: string) => choose(row, value),
      }),
  },
  {
    title: 'Score',
    key: 'score',
    width: 90,
    render: (row) => formatScore(row.score),
  },
  {
    title: 'Best',
    key: 'best',
    width: 160,
    render: (row) =>
      h(NText, { depth: 3 }, {
        default: () => (row.best ? `${row.best} (${formatScore(row.bestScore)})` : '—'),
      }),
  },
  {
    title: 'Evaluation',
    key: 'evaluation',
    width: 200,
    render: (row) => {
      const evaluation = row.evaluation
      if (!evaluation) return h(NText, { depth: 3 }, { default: () => '—' })
      if (evaluation.running) {
        return h(NText, { depth: 2 }, {
          default: () => `${evaluation.phase} ${evaluation.done}/${evaluation.total}`,
        })
      }
      if (evaluation.error) {
        return h(NText, { type: 'warning' }, { default: () => evaluation.error })
      }
      return h(NText, { depth: 3 }, {
        default: () =>
          evaluation.best
            ? `${evaluation.best} (${formatScore(evaluation.score)})`
            : 'no usable candidate',
      })
    },
  },
  {
    title: 'Latency',
    key: 'latency',
    width: 100,
    render: (row) => formatLatency(latency.value[row.name] ?? null),
  },
  {
    title: 'Health',
    key: 'health',
    width: 170,
    render: (row) =>
      h(NTag, { size: 'small', type: healthType(row.report?.health ?? '') }, {
        default: () => row.report?.health || 'no report',
      }),
  },
  {
    title: 'Reported revision',
    key: 'reportedRevision',
    width: 160,
    render: (row) =>
      h(NText, { depth: 3, title: row.report?.revision || '' }, {
        default: () => shortRevision(row.report?.revision),
      }),
  },
  {
    title: 'Last report',
    key: 'reportedAt',
    width: 170,
    render: (row) => formatTimestamp(row.report?.reportedAt ?? null),
  },
  {
    title: 'Actions',
    key: 'actions',
    width: 200,
    render: (row) =>
      h(NSpace, { size: 8 }, {
        default: () => [
          h(
            NButton,
            {
              size: 'small',
              disabled:
                row.mode !== 'auto' ||
                row.evaluation?.running === true ||
                busy.value === `auto:${row.name}`,
              loading: row.evaluation?.running === true || busy.value === `auto:${row.name}`,
              onClick: () => evaluate(row),
            },
            { default: () => 'Evaluate' },
          ),
          h(
            NButton,
            {
              size: 'small',
              loading: busy.value === `latency:${row.name}`,
              disabled: testTag(row) === null,
              onClick: () => test(row),
            },
            { default: () => 'Test latency' },
          ),
          h(
            NPopconfirm,
            { onPositiveClick: () => remove(row) },
            {
              trigger: () =>
                h(
                  NButton,
                  { size: 'small', type: 'error', disabled: row.reachable },
                  { default: () => 'Delete' },
                ),
              default: () => `Forget ${row.name}? It returns if its agent connects again.`,
            },
          ),
        ],
      }),
  },
])

function healthType(health: string): 'success' | 'warning' | 'error' | 'default' {
  if (health === 'ok') return 'success'
  if (health === 'no_active_subscriptions') return 'warning'
  if (health === '') return 'default'
  return 'error'
}

async function remove(machine: Machine) {
  try {
    await api.deleteMachine(machine.name)
    message.success(`${machine.name} deleted`)
    await store.refreshSilently()
  } catch (error) {
    message.error((error as Error).message)
  }
}

async function setMode(machine: Machine, auto: boolean) {
  if (auto === (machine.mode === 'auto')) return
  try {
    const result = await api.setMode(machine.name, auto ? 'auto' : 'manual')
    const detail =
      result.source === 'cached'
        ? ' · using the last measurements'
        : result.source === 'measuring'
          ? ' · measuring now'
          : result.source === 'agent'
            ? ` · kept ${result.selection} from sing-box`
            : ''
    message.success(`${machine.name}: ${auto ? 'auto' : 'manual'} selection${detail}`)
    await store.refreshSilently()
  } catch (error) {
    message.error((error as Error).message)
  }
}

async function evaluate(machine: Machine) {
  busy.value = `auto:${machine.name}`
  try {
    const result = await api.runAuto(machine.name)
    message.info(`evaluation ${result.status}`)
    const state = await api.getEvaluation(machine.name)
    if (state) store.setEvaluation(state)
    await store.loadMachines()
  } catch (error) {
    message.error((error as Error).message)
  } finally {
    busy.value = null
  }
}

async function choose(machine: Machine, value: string) {
  const current = store.machines.find((entry) => entry.name === machine.name)
  if (!value || !current || current.mode === 'auto' || value === current.selection) return
  try {
    const result = await api.setSelection(machine.name, value)
    await store.refreshSilently()
    if (result.applied) {
      message.success(`${machine.name} switched to ${result.selection}`)
    } else {
      message.warning(`${machine.name} is unreachable, desired egress queued: ${result.selection}`)
    }
  } catch (error) {
    message.error((error as Error).message)
  }
}

function testTag(machine: Machine): string | null {
  const tags = new Set(selectionOptions.value.map((option) => option.value))
  if (tags.has(machine.selection)) return machine.selection
  if (machine.best && tags.has(machine.best)) return machine.best
  return null
}

async function test(machine: Machine) {
  const tag = testTag(machine)
  if (!tag) {
    message.warning('automatic selection has not picked a node yet')
    return
  }
  busy.value = `latency:${machine.name}`
  try {
    const result = await api.runTest(machine.name, tag, 'latency')
    latency.value[machine.name] = result.latencyMs
    message.success(`${tag}: ${formatLatency(result.latencyMs)} via ${result.source}`)
  } catch (error) {
    message.error((error as Error).message)
  } finally {
    busy.value = null
  }
}

onMounted(() => {
  Promise.all([store.loadSubscriptions(), store.loadMachines()]).catch(() => undefined)
})
</script>

<template>
  <div class="toolbar">
    <h2 class="page-title">Machines</h2>
    <n-space>
      <n-button @click="store.loadMachines()">Refresh</n-button>
    </n-space>
  </div>

  <n-card v-if="!isCompact">
    <n-data-table :columns="columns" :data="store.machines" :bordered="false" :scroll-x="2070" />
  </n-card>

  <div v-else class="mobile-list">
    <n-card v-for="machine in store.machines" :key="machine.name" size="small">
      <div class="item-head">
        <div class="item-heading">
          <n-text strong>{{ machine.name }}</n-text>
          <n-text code class="text-break">{{ machine.address }}</n-text>
        </div>
        <n-tag :type="machine.reachable ? 'success' : 'error'" size="small">
          {{ machine.reachable ? machine.version ?? 'online' : 'unreachable' }}
        </n-tag>
      </div>

      <div class="field-grid">
        <div class="field">
          <n-text depth="3" class="field-label">Auto selection</n-text>
          <n-switch
            :value="machine.mode === 'auto'"
            @update:value="(value) => setMode(machine, value)"
          />
        </div>
        <div class="field">
          <n-text depth="3" class="field-label">Auto measure</n-text>
          <n-tag size="small" :type="machine.autoMeasure ? 'default' : 'warning'">
            {{ machine.autoMeasure ? 'scheduled' : 'manual only' }}
          </n-tag>
        </div>
        <div class="field field-wide">
          <n-text depth="3" class="field-label">Egress</n-text>
          <n-select
            :value="machine.selection"
            :options="selectionOptions"
            size="small"
            filterable
            :disabled="machine.mode === 'auto'"
            @update:value="(value) => choose(machine, value)"
          />
        </div>
        <div class="field">
          <n-text depth="3" class="field-label">Score</n-text>
          <n-text>{{ formatScore(machine.score) }}</n-text>
        </div>
        <div class="field">
          <n-text depth="3" class="field-label">Best</n-text>
          <n-text depth="3" class="text-break">
            {{ machine.best ? `${machine.best} (${formatScore(machine.bestScore)})` : '—' }}
          </n-text>
        </div>
        <div class="field field-wide">
          <n-text depth="3" class="field-label">Evaluation</n-text>
          <n-text v-if="!machine.evaluation" depth="3">—</n-text>
          <n-text v-else-if="machine.evaluation.running" depth="2">
            {{ machine.evaluation.phase }} {{ machine.evaluation.done }}/{{
              machine.evaluation.total
            }}
          </n-text>
          <n-text v-else-if="machine.evaluation.error" type="warning">
            {{ machine.evaluation.error }}
          </n-text>
          <n-text v-else depth="3">
            {{
              machine.evaluation.best
                ? `${machine.evaluation.best} (${formatScore(machine.evaluation.score)})`
                : 'no usable candidate'
            }}
          </n-text>
        </div>
        <div class="field">
          <n-text depth="3" class="field-label">Health</n-text>
          <n-tag size="small" :type="healthType(machine.report?.health ?? '')">
            {{ machine.report?.health || 'no report' }}
          </n-tag>
        </div>
        <div class="field">
          <n-text depth="3" class="field-label">Latency</n-text>
          <n-text>{{ formatLatency(latency[machine.name] ?? null) }}</n-text>
        </div>
        <div class="field">
          <n-text depth="3" class="field-label">Reported revision</n-text>
          <n-text depth="3" class="text-break" :title="machine.report?.revision || ''">
            {{ shortRevision(machine.report?.revision) }}
          </n-text>
        </div>
        <div class="field">
          <n-text depth="3" class="field-label">Last report</n-text>
          <n-text>{{ formatTimestamp(machine.report?.reportedAt ?? null) }}</n-text>
        </div>
      </div>

      <div class="item-actions">
        <n-button
          size="small"
          :disabled="
            machine.mode !== 'auto' ||
            machine.evaluation?.running === true ||
            busy === `auto:${machine.name}`
          "
          :loading="machine.evaluation?.running === true || busy === `auto:${machine.name}`"
          @click="evaluate(machine)"
        >
          Evaluate
        </n-button>
        <n-button
          size="small"
          :loading="busy === `latency:${machine.name}`"
          :disabled="testTag(machine) === null"
          @click="test(machine)"
        >
          Test latency
        </n-button>
        <n-popconfirm @positive-click="remove(machine)">
          <template #trigger>
            <n-button size="small" type="error" :disabled="machine.reachable">Delete</n-button>
          </template>
          Forget {{ machine.name }}? It returns if its agent connects again.
        </n-popconfirm>
      </div>
    </n-card>

    <n-card v-if="!store.machines.length">
      <n-text depth="3">No machines connected yet.</n-text>
    </n-card>
  </div>
</template>

<style scoped>
.field-wide {
  grid-column: 1 / -1;
}
</style>
