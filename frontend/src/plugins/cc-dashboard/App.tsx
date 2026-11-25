import { DashboardView } from './DashboardView'
import { useRoute } from './nav'
import { parseRoute } from './route'
import { SessionDetailView } from './SessionDetailView'
import { SessionTimelineView } from './SessionTimelineView'

export function App() {
  return (
    <main>
      <Page />
    </main>
  )
}

function Page() {
  const r = parseRoute(useRoute())
  switch (r.page) {
    case 'tab':
      return <DashboardView tab={r.tab} />
    case 'project':
      return <DashboardView tab="overview" projectId={r.projectId} />
    case 'session':
      return <SessionDetailView sessionId={r.sessionId} origin={r.origin} />
    case 'timeline':
      return <SessionTimelineView sessionId={r.sessionId} origin={r.origin} />
  }
}
