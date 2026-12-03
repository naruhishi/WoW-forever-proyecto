# Patches applied to TrinityCore (forever branch)

Every `*.patch` here is applied in name order right after the `git clone` (see the Dockerfile). The build stops if a
patch no longer applies: either it was merged into the branch (delete it) or it needs updating.

There is none at the moment: the branch now has all the earlier ones (checked against `forever` 0.1.40, 28 November
2026), so they were deleted:

| Former patch | Now in the forever branch |
|---|---|
| `0002-classic-surname-invite-and-names` | `normalizePlayerName` keeps the first word of "Name Surname"; `CMSG_PARTY_INVITE` is read in the 1.60 layout (6 + 9 bit lengths, realm address). |
| `0003-classic-contact-list-request` | `CMSG_SEND_CONTACT_LIST` skips the extra leading byte (friend list no longer empty). |
| `0004-classic-360-action-buttons` | `MAX_ACTION_BUTTONS` 360 and `character_action.button` `smallint` (`sql/custom/characters/2026_10_13_00_…`). |

A server that already applied the old `2026_10_17_00_characters_classic_action_buttons.sql` needs nothing: the
branch's own file makes the same change and is safe to run again.
