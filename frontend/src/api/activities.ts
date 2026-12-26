import { apiFetch } from './client';
import type { Activity, ActivityDetail, IntervalAlgorithm, IntervalResponse } from '../types';

export async function syncActivities(after?: number, before?: number) {
  return apiFetch<{ synced: number; deleted?: number; already_running?: boolean }>('/activities/sync', {
    method: 'POST',
    body: JSON.stringify({ after: after ?? null, before: before ?? null }),
  });
}

export interface ActivitiesSyncStatus {
  status: 'idle' | 'running' | 'finished' | 'failed';
  error?: string | null;
  last_success_at?: string | null;
  reconciled_until?: string | null;
  last_error_at?: string | null;
  webhook_backlog?: { pending: number; failed: number } | null;
}

export async function getActivitiesSyncStatus() {
  return apiFetch<ActivitiesSyncStatus>('/activities/sync/status');
}

export async function listActivities(limit = 50, offset = 0) {
  return apiFetch<Activity[]>(`/activities?limit=${limit}&offset=${offset}`);
}

export async function listRaces() {
  return apiFetch<Activity[]>('/activities/races');
}

export async function getActivity(id: string) {
  return apiFetch<ActivityDetail>(`/activities/${id}`);
}

export async function getIntervals(id: string, algorithm?: IntervalAlgorithm) {
  const query = algorithm ? `?algorithm=${algorithm}` : '';
  return apiFetch<IntervalResponse>(`/activities/${id}/intervals${query}`);
}

export async function updateActivityTag(id: string, tag: string) {
  return apiFetch<{ status: string }>(`/activities/${id}/tag`, {
    method: 'PATCH',
    body: JSON.stringify({tag}),
  });
}
