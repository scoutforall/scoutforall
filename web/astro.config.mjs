import { defineConfig, fontProviders } from 'astro/config'
import tailwindcss from '@tailwindcss/vite'
import sitemap from '@astrojs/sitemap'

export default defineConfig({
  base: '/',
  trailingSlash: 'always',
  site: 'https://scout4all.com/',
  // /en/ is the home page under a second address: its canonical is /
  integrations: [sitemap({ filter: (page) => page !== 'https://scout4all.com/en/' })],
  vite: {
    plugins: [tailwindcss()],
    // the browsers of Vite's defaults: the minifier (Lightning CSS, Astro 7)
    // keeps the prefixes they need (-webkit-backdrop-filter...)
    build: {
      cssTarget: ['chrome111', 'edge111', 'firefox114', 'safari16.4', 'ios16.4'],
    },
  },
  fonts: [
    {
      provider: fontProviders.local(),
      name: "InterLocal",
      cssVariable: "--font-inter",
      options: {
        variants: [
          { weight: 400, style: "normal", src: ["./src/assets/fonts/Inter-Regular.woff2"] },
          { weight: 600, style: "normal", src: ["./src/assets/fonts/Inter-SemiBold.woff2"] },
          { weight: 700, style: "normal", src: ["./src/assets/fonts/Inter-Bold.woff2"] },
        ],
      },
    },
    {
      provider: fontProviders.local(),
      name: "InterLocalDisplay",
      cssVariable: "--font-inter-display",
      options: {
        variants: [
          { weight: 400, style: "normal", src: ["./src/assets/fonts/InterDisplay-Regular.woff2"] },
          { weight: 500, style: "normal", src: ["./src/assets/fonts/InterDisplay-Medium.woff2"] },
          { weight: 600, style: "normal", src: ["./src/assets/fonts/InterDisplay-SemiBold.woff2"] },
        ],
      },
    },
    {
      provider: fontProviders.local(),
      name: "PlexMonoLocal",
      cssVariable: "--font-plex-mono",
      options: {
        variants: [
          { weight: 400, style: "normal", src: ["./src/assets/fonts/IBMPlexMono-Regular.ttf"] },
          { weight: 600, style: "normal", src: ["./src/assets/fonts/IBMPlexMono-SemiBold.ttf"] },
        ],
      },
    },
  ],
})
