<!-- A page per group of the gallery (path mode): /shots/web, /shots/iphone, …, and /shots itself showing the first,
listed by [group].paths.ts. Each page's title, description and canonical URL come from transformPageData in the config. -->

<Gallery v-bind="$params.gallery" />
