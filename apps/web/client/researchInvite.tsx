import { useState } from 'preact/hooks';
import type { ResearchInvitationLink } from '../researchCollaborationTypes';
import type { ResearchProjectDetail } from '../researchProjectTypes';
import { RichProse } from './richText';
import { base, enc, ErrorBox, Field, MutationState, stamp, tx, useMutation, type Item } from './researchShared';

const roleName = (role: string) => (role === 'reader' ? tx('只读成员', 'Reader') : tx('协作者', 'Collaborator'));
const linkStatus = (status: ResearchInvitationLink['status']) =>
  status === 'pending'
    ? tx('等待接受', 'Awaiting acceptance')
    : status === 'accepted'
      ? tx('已接受', 'Accepted')
      : tx('已撤销', 'Revoked');
export const invitationHref = (token: string) => `invite.html?${new URLSearchParams({ invite: token })}`;

export function ProjectInvitationLinks({
  project,
  links,
  refresh,
}: {
  project: ResearchProjectDetail;
  links: ResearchInvitationLink[];
  refresh(): void;
}) {
  const [role, setRole] = useState('reader'),
    [note, setNote] = useState(''),
    [confirmed, setConfirmed] = useState(false);
  const [created, setCreated] = useState<ResearchInvitationLink>(),
    [copied, setCopied] = useState(''),
    [copyError, setCopyError] = useState('');
  const create = useMutation(),
    revoke = useMutation();
  const shown = created && !links.some(link => link.id === created.id) ? [created, ...links] : links;
  const copy = async (link: ResearchInvitationLink) => {
    setCopied('');
    setCopyError('');
    try {
      await navigator.clipboard.writeText(new URL(invitationHref(link.token), location.href).href);
      setCopied(link.id);
    } catch {
      setCopyError(
        tx(
          '未能复制，请选中下面的邀请地址复制。',
          'Copy was unavailable. Select and copy the invitation address below.',
        ),
      );
    }
  };
  return (
    <section class="research-invitation-links" data-invitation-links>
      <details>
        <summary>{tx('用链接邀请同事', 'Invite a colleague with a link')}</summary>
        <p>
          {tx(
            '每个链接可由一位登录后的同事接受，无需公开个人主页。你可以在接受前撤销链接。',
            'Each link can be accepted by one signed-in colleague. A public profile is not required. You can revoke it before acceptance.',
          )}
        </p>
        <form
          class="research-form"
          onSubmit={event => {
            event.preventDefault();
            if (!confirmed) return;
            void create.run<Item<ResearchInvitationLink>>(
              'POST',
              `${base}/theorems/${enc(project.id)}/invitation-links`,
              {
                role,
                note,
                confirmed: true,
                expectedRevision: project.revision,
              },
              result => {
                setCreated(result.item);
                setConfirmed(false);
                refresh();
              },
            );
          }}
        >
          <label>
            {tx('加入后的角色', 'Role after joining')}
            <select
              data-invitation-link-role
              value={role}
              onChange={event => {
                setRole(event.currentTarget.value);
                setConfirmed(false);
              }}
            >
              <option value="reader">{roleName('reader')}</option>
              <option value="collaborator">{roleName('collaborator')}</option>
            </select>
          </label>
          <Field
            label={tx('给同事的说明（可选）', 'Message to your colleague (optional)')}
            value={note}
            onInput={value => {
              setNote(value);
              setConfirmed(false);
            }}
            multiline
            maxLength={4000}
          />
          <label class="research-check">
            <input
              type="checkbox"
              data-confirm-invitation-link
              checked={confirmed}
              onChange={event => setConfirmed(event.currentTarget.checked)}
            />
            {tx(
              '同意持链接的人登录后以所选角色加入；我会将链接发送给预期的同事。',
              'A signed-in holder of this link may join in the selected role. I will send it to my intended colleague.',
            )}
          </label>
          <button class="button" type="submit" data-create-invitation-link disabled={!confirmed || create.busy}>
            {tx('创建单人邀请链接', 'Create an invitation link')}
          </button>
          <MutationState action={create} />
        </form>
      </details>
      {shown.map(link => (
        <article key={link.id} class="collaboration-request" data-invitation-link={link.id}>
          <p>
            {roleName(link.role)} · {linkStatus(link.status)} · {stamp(link.createdAt)}
            {link.acceptedBy && <> · {link.acceptedBy.displayName}</>}
          </p>
          {link.note && <RichProse text={link.note} />}
          {link.status === 'pending' && (
            <>
              <label>
                {tx('邀请地址', 'Invitation address')}
                <input
                  class="research-invitation-address"
                  readOnly
                  value={new URL(invitationHref(link.token), location.href).href}
                  onFocus={event => event.currentTarget.select()}
                />
              </label>
              <div class="research-actions">
                <button class="button" type="button" data-copy-invitation-link onClick={() => void copy(link)}>
                  {copied === link.id ? tx('已复制', 'Copied') : tx('复制邀请链接', 'Copy invitation link')}
                </button>
                <button
                  class="text-button"
                  type="button"
                  data-revoke-invitation-link
                  disabled={revoke.busy}
                  onClick={() =>
                    void revoke.run<Item<ResearchInvitationLink>>(
                      'POST',
                      `${base}/theorems/${enc(project.id)}/invitation-links/${enc(link.id)}/revoke`,
                      { expectedRevision: link.revision },
                      result => {
                        if (created?.id === result.item.id) setCreated(result.item);
                        refresh();
                      },
                    )
                  }
                >
                  {tx('撤销链接', 'Revoke link')}
                </button>
              </div>
            </>
          )}
          {link.status === 'accepted' && (
            <p>{tx('已加入的成员可在成员列表中管理。', 'Manage the colleague’s access in the member list.')}</p>
          )}
        </article>
      ))}
      <ErrorBox message={copyError} />
      <MutationState action={revoke} />
      {(create.error || revoke.error) && (
        <button class="text-button" type="button" onClick={refresh}>
          {tx('重新读取邀请与成员状态', 'Reload invitation and membership status')}
        </button>
      )}
    </section>
  );
}
