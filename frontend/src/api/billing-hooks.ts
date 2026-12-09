// The billing tab's reads and actions: plans bought through Stripe Checkout, credit packs, automatic reloads, the
// billing email, payment methods and invoices (moved out of hooks.ts, which had reached its length cap).
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { del, get, post, request } from './client'
import { keys, orgPath } from './hooks'

const enc = encodeURIComponent

/** Stripe Checkout for a plan: the browser goes to Stripe and comes back to the billing page. */
export function useCheckout(org: string) {
  return useMutation({
    mutationFn: (plan: string) => post<{ url: string }>(`${orgPath(org)}/billing/checkout`, { plan }),
    onSuccess: ({ url }) => window.location.assign(url),
  })
}

/** Stripe Checkout for credit packs (Team only). */
export function useBuyPacks(org: string) {
  return useMutation({
    mutationFn: (packs: number) => post<{ url: string }>(`${orgPath(org)}/billing/packs`, { packs }),
    onSuccess: ({ url }) => window.location.assign(url),
  })
}

/** How many packs automatic reloads may buy in a month (0 turns them off). */
export function useSetAutoReload(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (packs: number) => request('PUT', `${orgPath(org)}/billing/auto-reload`, { packs }),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}

/** Stripe's customer portal: the card, invoices, cancelling. */
export function useBillingPortal(org: string) {
  return useMutation({
    mutationFn: () => post<{ url: string }>(`${orgPath(org)}/billing/portal`, {}),
    onSuccess: ({ url }) => window.location.assign(url),
  })
}

/** Where an organization's billing emails go (empty: its admins). */
export function useBillingEmail(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (billing_email: string) =>
      request<{ billing_email: string | null }>('PUT', `${orgPath(org)}/billing-email`, { billing_email }),
    onSuccess: () => qc.invalidateQueries({ queryKey: keys.org(org) }),
  })
}

export type PaymentMethod = {
  id: string
  type: string
  brand: string | null
  last4: string | null
  exp_month: number | null
  exp_year: number | null
  default: boolean
}

export type Invoice = {
  id: string
  number: string | null
  created: number
  description: string | null
  total: number
  currency: string
  status: 'draft' | 'open' | 'paid' | 'uncollectible' | 'void'
  pdf: string | null
  url: string | null
}

/** The organization's saved payment methods (admins only). */
export function usePaymentMethods(org: string) {
  return useQuery({
    queryKey: ['payment-methods', org],
    queryFn: () => get<{ methods: PaymentMethod[] }>(`${orgPath(org)}/billing/payment-methods`),
  })
}

/** "Add payment method": off to Stripe Checkout (setup mode), which comes back to the tab. */
export function useAddPaymentMethod(org: string) {
  return useMutation({
    mutationFn: () => post<{ url: string }>(`${orgPath(org)}/billing/payment-methods/setup`, {}),
    onSuccess: ({ url }) => window.location.assign(url),
  })
}

export function useMakeDefaultMethod(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (id: string) => post(`${orgPath(org)}/billing/payment-methods/${enc(id)}/default`, {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['payment-methods', org] }),
  })
}

export function useRemoveMethod(org: string) {
  const qc = useQueryClient()
  return useMutation({
    mutationFn: (id: string) => del(`${orgPath(org)}/billing/payment-methods/${enc(id)}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['payment-methods', org] }),
  })
}

/** The organization's Stripe invoices, newest first, 20 a page (Stripe's cursor). */
export function useInvoices(org: string) {
  return useInfiniteQuery({
    queryKey: ['invoices', org],
    initialPageParam: '',
    queryFn: ({ pageParam }) =>
      get<{ invoices: Invoice[]; has_more: boolean }>(
        `${orgPath(org)}/billing/invoices${pageParam ? `?after=${enc(pageParam)}` : ''}`,
      ),
    getNextPageParam: (last) => (last.has_more && last.invoices.length ? last.invoices[last.invoices.length - 1].id : undefined),
  })
}
