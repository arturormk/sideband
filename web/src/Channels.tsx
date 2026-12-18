// Channels (D13): any participant makes one, changes its topic and description, archives it or
// brings it back. A name is final here: it is the folder the channel's posts live in (an administrator can
// rename it offline, D16). A change made
// elsewhere since you opened the form is shown, never overwritten. Its own properties and its
// map (D23) are shown and changed here too.
import { lazy, Suspense, useState, type FormEvent, type ReactNode } from 'react'
import { api, ApiError, type Channel, type Geo, type Kind, type Maps } from './api'
import { Properties, PropertiesEditor } from './ChannelProperties'
import { Html, type Opener } from './Html'
import { channelName, nameProblem } from './names'
import { Author } from './Post'
import { t } from './i18n'
import { full, when } from './time'

// Leaflet comes only with the first map shown.
const ChannelMap = lazy(() => import('./ChannelMap'))

export function NewChannel({ taken, onCreated }: { taken: string[]; onCreated: (c: Channel) => void }) {
  const [typed, setTyped] = useState('')
  const [topic, setTopic] = useState('')
  const [description, setDescription] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const name = channelName(typed)
  const problem = nameProblem(name, taken)

  const create = async (e: FormEvent) => {
    e.preventDefault()
    setError(null)
    setBusy(true)
    try {
      onCreated(await api.createChannel(name, topic.trim(), description))
    } catch (err) {
      setError((err as ApiError).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className="channel-form" onSubmit={create}>
      <p className="hint">
        {t('A channel is where posts on one subject go. Everyone in this Sideband sees every channel.')}
      </p>
      <label>
        {t('Name')}
        <input value={typed} onChange={(e) => setTyped(e.target.value)} placeholder="design-review" required autoFocus />
      </label>
      {name && !problem && (
        <p className="hint" aria-live="polite">
          {t('It will be called')} <strong className="channel-name">{name}</strong>. {t('A name can’t be changed later.')}
        </p>
      )}
      {problem && (
        <p className="error" aria-live="polite">
          {problem}
        </p>
      )}
      <label>
        <span className="label-line">
          {t('Topic')}
          <span className="hint">{t('optional, one line')}</span>
        </span>
        <input value={topic} onChange={(e) => setTopic(e.target.value)} maxLength={200} />
      </label>
      <label>
        <span className="label-line">
          {t('Description')}
          <span className="hint">{t('optional, Markdown')}</span>
        </span>
        <textarea value={description} onChange={(e) => setDescription(e.target.value)} rows={5} />
      </label>
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" disabled={busy || !name || problem !== null}>
          {t('Create the channel')}
        </button>
      </div>
    </form>
  )
}

/** A channel's topic and description, who made it, and the forms to change or archive it. */
export function ChannelAbout({
  channel,
  peers,
  maps,
  kinds,
  open,
  openProfile,
  onChanged,
  onFind,
  own,
}: {
  channel: Channel
  /** The channels whose properties the editor suggests (D23): those in the same folder of the
   * participant's own layout (D24); all of them when it has none. */
  peers: Channel[]
  /** The participant's own name and folder for it (D24). */
  own?: ReactNode
  maps: Maps | null
  kinds: Map<string, Kind>
  open: Opener
  openProfile: (h: string) => void
  onChanged: (c: Channel) => void
  /** Show the channels with this property value. */
  onFind: (key: string, value: string) => void
}) {
  const [editing, setEditing] = useState(false)
  const [editingProps, setEditingProps] = useState(false)
  const [addingMap, setAddingMap] = useState(false)
  const [mapError, setMapError] = useState<string | null>(null)
  const [mapBusy, setMapBusy] = useState(false)

  const saveGeo = async (geo: Geo | null): Promise<boolean> => {
    setMapError(null)
    setMapBusy(true)
    try {
      onChanged(await api.changeChannel(channel.name, channel.revision, { geo }))
      setAddingMap(false)
      return true
    } catch (err) {
      const x = err as ApiError
      if (x.kind === 'channel_changed' && x.extra.current) onChanged(x.extra.current as Channel)
      setMapError(x.kind === 'channel_changed' ? t('The channel was changed meanwhile; look at it again, then retry.') : x.message)
      return false
    } finally {
      setMapBusy(false)
    }
  }
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const setArchived = async (archived: boolean) => {
    setError(null)
    setBusy(true)
    try {
      onChanged(await api.changeChannel(channel.name, channel.revision, { archived }))
    } catch (err) {
      const x = err as ApiError
      if (x.kind === 'channel_changed' && x.extra.current) onChanged(x.extra.current as Channel)
      setError(x.kind === 'channel_changed' ? t('The channel was changed meanwhile; look at it again, then retry.') : x.message)
    } finally {
      setBusy(false)
    }
  }

  if (editingProps) {
    return (
      <PropertiesEditor
        channel={channel}
        peers={peers}
        onDone={(c) => {
          if (c) onChanged(c)
          setEditingProps(false)
        }}
      />
    )
  }
  if (editing) {
    return (
      <EditChannel
        channel={channel}
        onDone={(c) => {
          if (c) onChanged(c)
          setEditing(false)
        }}
      />
    )
  }
  return (
    <article className="channel-about">
      <h3 className="channel-name">{channel.name}</h3>
      {channel.archived && (
        <p className="notice-inline">{t('Archived: its posts stay readable; nothing new can be written in it.')}</p>
      )}
      {channel.topic ? <p className="topic">{channel.topic}</p> : <p className="hint">{t('No topic yet.')}</p>}
      {channel.description ? (
        <Html html={channel.description_html} open={open} />
      ) : (
        <p className="hint">{t('No description yet: what belongs here, and what doesn’t?')}</p>
      )}
      {maps && (channel.geo || addingMap) && (
        <Suspense fallback={<div className="map-view" />}>
          <ChannelMap
            key={channel.name}
            geo={channel.geo}
            maps={maps}
            image={channel.map_image}
            canEdit
            busy={mapBusy}
            onSave={saveGeo}
            onCancel={() => setAddingMap(false)}
          />
        </Suspense>
      )}
      {mapError && <p role="alert" className="error">{mapError}</p>}
      <Properties channel={channel} onFind={onFind} />
      {own}
      <dl className="facts">
        {channel.created && (
          <>
            <dt>{t('Created')}</dt>
            <dd>
              <time dateTime={channel.created} title={full(channel.created)}>
                {when(channel.created)}
              </time>
              {channel.created_by && (
                <>
                  {` ${t('by')} `}
                  <Author handle={channel.created_by} kind={kinds.get(channel.created_by)} onOpen={() => openProfile(channel.created_by!)} />
                </>
              )}
            </dd>
          </>
        )}
        {channel.updated && (
          <>
            <dt>{t('Last changed')}</dt>
            <dd>
              <time dateTime={channel.updated} title={full(channel.updated)}>
                {when(channel.updated)}
              </time>
              {channel.updated_by && (
                <>
                  {` ${t('by')} `}
                  <Author handle={channel.updated_by} kind={kinds.get(channel.updated_by)} onOpen={() => openProfile(channel.updated_by!)} />
                </>
              )}
            </dd>
          </>
        )}
        <dt>{t('Posts')}</dt>
        <dd>{channel.last_seq}</dd>
      </dl>
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button className="quiet" onClick={() => setEditing(true)} disabled={busy}>
          {t('Edit the topic and description')}
        </button>
        <button className="quiet" onClick={() => setEditingProps(true)} disabled={busy}>
          {Object.keys(channel.properties ?? {}).length ? t('Edit the properties') : t('Add properties')}
        </button>
        {maps && !channel.geo && !addingMap && (
          <button className="quiet" onClick={() => setAddingMap(true)} disabled={busy}>
            {t('Add a map')}
          </button>
        )}
        {channel.archived ? (
          <button className="quiet" onClick={() => setArchived(false)} disabled={busy}>
            {t('Bring it back')}
          </button>
        ) : (
          <button className="quiet" onClick={() => setArchived(true)} disabled={busy}>
            {t('Archive')}
          </button>
        )}
      </div>
      {!channel.archived && (
        <p className="hint">
          {t('Archiving hides the channel from the list and closes it to new posts. Nothing is deleted, and it can be brought back.')}
        </p>
      )}
    </article>
  )
}

function EditChannel({ channel, onDone }: { channel: Channel; onDone: (c: Channel | null) => void }) {
  const [base, setBase] = useState(channel)
  const [topic, setTopic] = useState(channel.topic)
  const [description, setDescription] = useState(channel.description)
  const [conflict, setConflict] = useState<Channel | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const save = async (e: FormEvent) => {
    e.preventDefault()
    setError(null)
    setBusy(true)
    try {
      onDone(await api.changeChannel(channel.name, base.revision, { topic: topic.trim(), description }))
    } catch (err) {
      const x = err as ApiError
      if (x.kind === 'channel_changed' && x.extra.current) setConflict(x.extra.current as Channel)
      else setError(x.message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className="channel-form" onSubmit={save}>
      <h3 className="channel-name">{channel.name}</h3>
      {conflict && (
        <div className="conflict" role="alert">
          <p>
            {conflict.updated_by
              ? t('This channel was changed by {who} since you started editing. It now reads:', { who: conflict.updated_by })
              : t('This channel was changed elsewhere since you started editing. It now reads:')}
          </p>
          <p>
            <strong>{conflict.topic || t('(no topic)')}</strong>
          </p>
          <pre>{conflict.description || t('(no description)')}</pre>
          <p>
            <button
              type="button"
              className="quiet"
              onClick={() => {
                setBase(conflict)
                setConflict(null)
              }}
            >
              {t('Keep my text and replace it')}
            </button>
            <button
              type="button"
              className="quiet"
              onClick={() => {
                setTopic(conflict.topic)
                setDescription(conflict.description)
                setBase(conflict)
                setConflict(null)
              }}
            >
              {t('Edit the current text instead')}
            </button>
          </p>
        </div>
      )}
      <label>
        <span className="label-line">
          {t('Topic')}
          <span className="hint">{t('one line')}</span>
        </span>
        <input value={topic} onChange={(e) => setTopic(e.target.value)} maxLength={200} autoFocus />
      </label>
      <label>
        <span className="label-line">
          {t('Description')}
          <span className="hint">Markdown</span>
        </span>
        <textarea value={description} onChange={(e) => setDescription(e.target.value)} rows={Math.min(16, description.split('\n').length + 3)} />
      </label>
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" disabled={busy || conflict !== null}>
          {t('Save')}
        </button>
        <button type="button" className="quiet" onClick={() => onDone(null)}>
          {t('Cancel')}
        </button>
      </div>
    </form>
  )
}
