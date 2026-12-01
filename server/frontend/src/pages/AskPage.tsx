import { RequestBox } from '../components/RequestBox'

/** "Ask for something": the setup page's request box, reachable any time from the account menu. */
export function AskPage() {
  return (
    <div className="page page-narrow">
      <div className="page-head">
        <h1>Ask for something</h1>
      </div>
      <RequestBox title="What do you need from VisualCI?" />
    </div>
  )
}
