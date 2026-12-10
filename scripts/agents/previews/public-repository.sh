# shellcheck shell=bash
# sc-12351's preview (scripts/agents/preview.sh): three projects' Settings. One linked to a public open source
# repository (public, on the open source credits), one linked to a private repository (private), and one not linked
# (no Visibility section at all).
work=$1
mkdir -p "$work/web"
png "$work/web/home.png" 40 160 80
for p in oss private unlinked; do
  project "acme/$p"
  send main "a00000${#p}" "$work" >/dev/null
done
sql "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/oss', repository_id = '42',
       repository_public = true, public = true, open_source = true, open_source_note = 'Public, MIT.'
     WHERE slug = 'oss'"
sql "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/private', repository_id = '43',
       repository_public = false, public = false WHERE slug = 'private'"
shoot /acme/oss?tab=settings
shoot /acme/private?tab=settings
shoot /acme/unlinked?tab=settings
echo "acme/oss: public open source repository; acme/private: private repository; acme/unlinked: no repository"
open_at /acme/oss?tab=settings
