import "@testing-library/jest-dom/vitest"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react"
import { beforeEach, describe, expect, it, vi } from "vitest"
import type { ReactNode } from "react"
import type { FortuneoSessionStatus } from "@/types/api"

const { apiGet, apiPost, apiDelete } = vi.hoisted(() => ({
  apiGet: vi.fn(),
  apiPost: vi.fn(),
  apiDelete: vi.fn(),
}))

vi.mock("@/lib/api-client", () => ({
  api: { get: apiGet, post: apiPost, delete: apiDelete },
}))
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}))

const { FortuneoTab } = await import("./FortuneoTab")
const { SignInContext } = await import("@/features/sync/sign-in-again")

const inactiveStatus: FortuneoSessionStatus = {
  isActive: false,
  expiresAt: null,
  syncStatus: "IDLE",
  lastSyncStartedAt: null,
  lastSyncCompletedAt: null,
  lastSyncError: null,
  credentialsRemembered: false,
  loginRemembered: false,
  reconnectUnanswered: false,
}

function renderTab(onConnected?: () => void, fromSyncAll = false) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  function Wrapper({ children }: { children: ReactNode }) {
    return (
      <QueryClientProvider client={client}>
        <SignInContext value={fromSyncAll ? () => {} : null}>{children}</SignInContext>
      </QueryClientProvider>
    )
  }
  return render(<FortuneoTab onConnected={onConnected} />, { wrapper: Wrapper })
}

describe("FortuneoTab authentication flow", () => {
  beforeEach(() => {
    apiGet.mockReset()
    apiPost.mockReset()
    apiDelete.mockReset()
    apiGet.mockResolvedValue({ data: inactiveStatus })
  })

  it("submits credentials then the six-digit OTP with the process id", async () => {
    apiPost.mockImplementation((url: string) => {
      if (url === "/fortuneo/auth/initiate") {
        return Promise.resolve({
          data: { processId: "process-123", mfaRequired: true, mfaType: "OTP" },
        })
      }
      if (url === "/fortuneo/auth/complete") {
        return Promise.resolve({
          data: {
            ...inactiveStatus,
            isActive: true,
            syncStatus: "QUEUED",
          },
        })
      }
      return Promise.reject(new Error(`Unexpected POST ${url}`))
    })

    renderTab()
    fireEvent.change(await screen.findByLabelText("sync.fortuneo.login"), {
      target: { value: "client-42" },
    })
    fireEvent.change(screen.getByLabelText("sync.fortuneo.password"), {
      target: { value: "secret" },
    })
    fireEvent.click(
      screen.getByRole("button", { name: "sync.fortuneo.connect" })
    )

    fireEvent.change(
      await screen.findByLabelText("sync.fortuneo.otpCode"),
      { target: { value: "12a3456" } }
    )
    expect(screen.getByLabelText("sync.fortuneo.otpCode")).toHaveValue(
      "123456"
    )
    fireEvent.click(
      screen.getByRole("button", { name: "sync.fortuneo.validate" })
    )

    await waitFor(() =>
      expect(apiPost).toHaveBeenCalledWith("/fortuneo/auth/complete", {
        processId: "process-123",
        code: "123456",
      })
    )
  })

  it("closes the account wizard only after the background import succeeds", async () => {
    const onConnected = vi.fn()
    let serverStatus = inactiveStatus
    apiGet.mockImplementation(() => Promise.resolve({ data: serverStatus }))
    apiPost.mockImplementation((url: string) => {
      if (url === "/fortuneo/auth/initiate") {
        return Promise.resolve({
          data: { processId: "process-123", mfaRequired: true, mfaType: "OTP" },
        })
      }
      if (url === "/fortuneo/auth/complete") {
        serverStatus = {
          ...inactiveStatus,
          isActive: true,
          syncStatus: "SUCCESS",
          lastSyncCompletedAt: "2026-07-26T10:00:00Z",
        }
        return Promise.resolve({
          data: {
            ...inactiveStatus,
            isActive: true,
            syncStatus: "QUEUED",
          },
        })
      }
      return Promise.reject(new Error(`Unexpected POST ${url}`))
    })

    renderTab(onConnected)
    fireEvent.change(await screen.findByLabelText("sync.fortuneo.login"), {
      target: { value: "client-42" },
    })
    fireEvent.change(screen.getByLabelText("sync.fortuneo.password"), {
      target: { value: "secret" },
    })
    fireEvent.click(
      screen.getByRole("button", { name: "sync.fortuneo.connect" })
    )
    fireEvent.change(
      await screen.findByLabelText("sync.fortuneo.otpCode"),
      { target: { value: "123456" } }
    )
    fireEvent.click(
      screen.getByRole("button", { name: "sync.fortuneo.validate" })
    )

    expect(onConnected).not.toHaveBeenCalled()
    await waitFor(() => expect(onConnected).toHaveBeenCalledOnce())
  })

  it("maps a coded 401 completion failure to the OTP error", async () => {
    apiPost.mockImplementation((url: string) => {
      if (url === "/fortuneo/auth/initiate") {
        return Promise.resolve({
          data: { processId: "process-123", mfaRequired: true, mfaType: "OTP" },
        })
      }
      if (url === "/fortuneo/auth/complete") {
        return Promise.reject({
          response: {
            status: 401,
            data: { code: "INVALID_OTP", detail: "Authentication failed" },
          },
        })
      }
      return Promise.reject(new Error(`Unexpected POST ${url}`))
    })

    renderTab()
    fireEvent.change(await screen.findByLabelText("sync.fortuneo.login"), {
      target: { value: "client-42" },
    })
    fireEvent.change(screen.getByLabelText("sync.fortuneo.password"), {
      target: { value: "secret" },
    })
    fireEvent.click(
      screen.getByRole("button", { name: "sync.fortuneo.connect" })
    )
    fireEvent.change(
      await screen.findByLabelText("sync.fortuneo.otpCode"),
      { target: { value: "123456" } }
    )
    fireEvent.click(
      screen.getByRole("button", { name: "sync.fortuneo.validate" })
    )

    expect(
      await screen.findByText("sync.fortuneo.errors.invalidCode")
    ).toBeInTheDocument()
  })

  it("shows a rate-limit error without retaining the password", async () => {
    apiPost.mockRejectedValue({
      response: { status: 429, data: { detail: "Too many attempts" } },
    })
    renderTab()
    fireEvent.change(await screen.findByLabelText("sync.fortuneo.login"), {
      target: { value: "client-42" },
    })
    fireEvent.change(screen.getByLabelText("sync.fortuneo.password"), {
      target: { value: "secret" },
    })
    fireEvent.click(
      screen.getByRole("button", { name: "sync.fortuneo.connect" })
    )

    expect(
      await screen.findByText("sync.fortuneo.errors.tooManyAttempts")
    ).toBeInTheDocument()
    fireEvent.click(screen.getByRole("button", { name: "common.retry" }))
    expect(screen.getByLabelText("sync.fortuneo.password")).toHaveValue("")
  })

  it("shows progress and reports a manual sync failure", async () => {
    apiGet.mockResolvedValue({
      data: { ...inactiveStatus, isActive: true },
    })
    let rejectSync!: (reason?: unknown) => void
    apiPost.mockImplementation((url: string) => {
      if (url === "/fortuneo/sync") {
        return new Promise((_resolve, reject) => {
          rejectSync = reject
        })
      }
      return Promise.reject(new Error(`Unexpected POST ${url}`))
    })

    renderTab()
    fireEvent.click(
      await screen.findByRole("button", { name: "sync.fortuneo.sync" })
    )

    expect(
      await screen.findByRole("button", { name: "sync.fortuneo.syncing" })
    ).toHaveAttribute('aria-disabled', 'true')
    rejectSync({})
    expect(
      await screen.findByText("sync.fortuneo.errors.serverError")
    ).toBeInTheDocument()
  })
})

describe("FortuneoTab remembered credentials", () => {
  let serverStatus: FortuneoSessionStatus
  let answers: Record<string, () => Promise<unknown>>
  const otpPending = () => Promise.resolve({ data: { processId: "process-123", mfaRequired: true, mfaType: "OTP" } })
  const refused = (code: string) => () => Promise.reject({ response: { status: 422, data: { code } } })
  const key = (suffix: string) => `sync.fortuneo.${suffix}`
  const click = (suffix: string) => fireEvent.click(screen.getByRole("button", { name: key(suffix) }))
  const box = () => screen.getByRole("checkbox", { name: key("remember") })
  const typePassword = () =>
    fireEvent.change(screen.getByLabelText(key("password")), { target: { value: "secret" } })

  beforeEach(() => {
    serverStatus = { ...inactiveStatus, credentialsRemembered: true, loginRemembered: true }
    answers = {
      "/fortuneo/auth/initiate": otpPending,
      "/fortuneo/auth/reconnect": otpPending,
      "/fortuneo/auth/complete": () =>
        Promise.resolve({ data: { ...serverStatus, isActive: true, syncStatus: "QUEUED" } }),
    }
    apiGet.mockReset().mockImplementation(() => Promise.resolve({ data: serverStatus }))
    apiPost.mockReset().mockImplementation((url: string) => answers[url]())
    apiDelete.mockReset().mockImplementation(() => {
      serverStatus = inactiveStatus
      return Promise.resolve({ data: null })
    })
  })

  it("offers an unticked box and sends the choice", async () => {
    serverStatus = inactiveStatus
    renderTab()
    fireEvent.change(await screen.findByLabelText(key("login")), { target: { value: "client-42" } })
    typePassword()
    expect(box()).not.toBeChecked()
    expect(screen.queryByRole("button", { name: key("reconnect") })).not.toBeInTheDocument()
    expect(screen.queryByRole("button", { name: key("forgetCredentials") })).not.toBeInTheDocument()

    fireEvent.click(box())
    click("connect")

    await screen.findByLabelText(key("otpCode"))
    expect(apiPost).toHaveBeenCalledWith("/fortuneo/auth/initiate", {
      login: "client-42", password: "secret", remember: true,
    })
  })

  it("reconnects in one click, then only asks for the code", async () => {
    renderTab()
    fireEvent.click(await screen.findByRole("button", { name: key("reconnect") }))

    fireEvent.change(await screen.findByLabelText(key("otpCode")), { target: { value: "123456" } })
    click("validate")

    await waitFor(() => expect(apiPost).toHaveBeenCalledWith("/fortuneo/auth/complete", {
      processId: "process-123", code: "123456",
    }))
    expect(apiPost).toHaveBeenCalledWith("/fortuneo/auth/reconnect")
    expect(apiPost).not.toHaveBeenCalledWith("/fortuneo/auth/initiate", expect.anything())
  })

  it("shows no form until the member asks for it, and moves the focus with it", async () => {
    renderTab()
    const reconnect = await screen.findByRole("button", { name: key("reconnect") })
    expect(screen.queryByLabelText(key("password"))).not.toBeInTheDocument()
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument()
    expect(screen.queryByRole("button", { name: key("connect") })).not.toBeInTheDocument()

    click("useOtherCredentials")
    expect(reconnect).not.toBeInTheDocument()
    expect(screen.getByText(key("rememberedIdentifier"))).toBeInTheDocument()
    expect(screen.getByLabelText(key("password"))).toHaveFocus()
    expect(box()).toBeChecked()

    typePassword()
    click("useRememberedCredentials")
    expect(screen.queryByLabelText(key("password"))).not.toBeInTheDocument()
    expect(screen.getByRole("button", { name: key("useOtherCredentials") })).toHaveFocus()
    click("useOtherCredentials")
    expect(screen.getByLabelText(key("password"))).toHaveValue("")

    click("useRememberedCredentials")
    answers["/fortuneo/auth/reconnect"] = refused("UPSTREAM_UNAVAILABLE")
    click("reconnect")
    fireEvent.click(await screen.findByRole("button", { name: "common.retry" }))
    expect(screen.getByRole("button", { name: key("useOtherCredentials") })).not.toHaveFocus()
  })

  it("sends nothing else while it reconnects", async () => {
    answers["/fortuneo/auth/reconnect"] = () => new Promise(() => {})
    renderTab()
    fireEvent.click(await screen.findByRole("button", { name: key("reconnect") }))

    await waitFor(() => expect(screen.getByRole("button", { name: key("forgetCredentials") }))
      .toHaveAttribute("aria-disabled", "true"))
    expect(screen.getByRole("button", { name: key("useOtherCredentials") })).toHaveAttribute("aria-disabled", "true")
  })

  it("only asks for the password once it was forgotten", async () => {
    answers["/fortuneo/auth/reconnect"] = () => {
      serverStatus = { ...serverStatus, credentialsRemembered: false }
      return refused("PASSWORD_FORGOTTEN")()
    }
    renderTab()
    fireEvent.click(await screen.findByRole("button", { name: key("reconnect") }))

    expect(await screen.findByText(key("errors.passwordForgotten"))).toBeInTheDocument()
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: key("reconnect") })).not.toBeInTheDocument())
    expect(screen.getByText(key("rememberedIdentifier"))).toBeInTheDocument()
    expect(screen.queryByLabelText(key("login"))).not.toBeInTheDocument()
    expect(screen.queryByRole("button", { name: key("useRememberedCredentials") })).not.toBeInTheDocument()
    expect(screen.getByLabelText(key("password"))).toHaveFocus()
    expect(box()).toBeChecked()

    typePassword()
    click("connect")
    await screen.findByLabelText(key("otpCode"))
    expect(apiPost).toHaveBeenCalledWith("/fortuneo/auth/initiate", {
      login: "", password: "secret", remember: true,
    })
  })

  it("asks for the forgotten password before the status says so", async () => {
    answers["/fortuneo/auth/reconnect"] = refused("PASSWORD_FORGOTTEN")
    renderTab()
    fireEvent.click(await screen.findByRole("button", { name: key("reconnect") }))

    expect(await screen.findByText(key("errors.passwordForgotten"))).toBeInTheDocument()
    expect(screen.getByLabelText(key("password"))).toHaveFocus()
    expect(screen.queryByRole("button", { name: key("reconnect") })).not.toBeInTheDocument()
  })

  it("says that Fortuneo did not answer and leaves both ways on", async () => {
    answers["/fortuneo/auth/reconnect"] = refused("RECONNECT_UNANSWERED")
    renderTab()
    fireEvent.click(await screen.findByRole("button", { name: key("reconnect") }))

    expect(await screen.findByText(key("errors.reconnectUnanswered"))).toBeInTheDocument()
    expect(screen.queryByRole("button", { name: "common.retry" })).not.toBeInTheDocument()
    expect(screen.getByRole("button", { name: key("reconnect") })).toBeInTheDocument()
    click("useOtherCredentials")
    expect(screen.getByLabelText(key("password"))).toHaveFocus()
    expect(screen.getByText(key("errors.reconnectUnanswered"))).toBeInTheDocument()
  })

  it("reconnects at once from the Sync all dialog", async () => {
    renderTab(undefined, true)
    await screen.findByLabelText(key("otpCode"))
    expect(apiPost).toHaveBeenCalledExactlyOnceWith("/fortuneo/auth/reconnect")
  })

  it.each([true, false])("asks before a second attempt, from the Sync all dialog: %s", async (fromSyncAll) => {
    serverStatus = {
      ...serverStatus, syncStatus: "FAILED", lastSyncError: "SESSION_EXPIRED", reconnectUnanswered: true,
    }
    renderTab(undefined, fromSyncAll)

    expect(await screen.findByText(key("errors.reconnectUnanswered"))).toBeInTheDocument()
    if (fromSyncAll) await waitFor(() => expect(apiGet).toHaveBeenCalledTimes(2))
    expect(screen.queryByRole("button", { name: /report/i })).not.toBeInTheDocument()
    expect(screen.queryByRole("button", { name: "common.retry" })).not.toBeInTheDocument()
    expect(apiPost).not.toHaveBeenCalled()

    click("reconnect")
    await screen.findByLabelText(key("otpCode"))
    expect(screen.queryByText(key("errors.reconnectUnanswered"))).not.toBeInTheDocument()
  })

  it("says that the status cannot be read rather than that Fortuneo did not answer", async () => {
    apiGet.mockReset()
      .mockResolvedValueOnce({ data: { ...serverStatus, reconnectUnanswered: true } })
      .mockRejectedValue({ response: { status: 503 } })
    renderTab(undefined, true)
    await waitFor(() => expect(apiGet).toHaveBeenCalledTimes(2))
    expect(await screen.findByRole("button", { name: "common.retry" })).toBeInTheDocument()
    expect(screen.queryByText(key("errors.reconnectUnanswered"))).not.toBeInTheDocument()
  })

  it("reads the status again before it reconnects from the Sync all dialog", async () => {
    apiGet.mockReset()
      .mockResolvedValueOnce({ data: serverStatus })
      .mockResolvedValue({ data: { ...serverStatus, reconnectUnanswered: true } })
    renderTab(undefined, true)
    expect(await screen.findByText(key("errors.reconnectUnanswered"))).toBeInTheDocument()
    expect(apiPost).not.toHaveBeenCalled()
  })

  it.each([true, false])("sends the password once at most while it reads the status again, closed: %s", async (closed) => {
    let answer!: (value: unknown) => void
    apiGet.mockReset()
      .mockResolvedValueOnce({ data: serverStatus })
      .mockReturnValueOnce(new Promise((resolve) => { answer = resolve }))
      .mockResolvedValue({ data: serverStatus })
    const { unmount } = renderTab(undefined, true)
    await waitFor(() => expect(apiGet).toHaveBeenCalledTimes(2))
    const reconnect = screen.getByRole("button", { name: key("reconnect") })
    await waitFor(() => expect(reconnect).toHaveAttribute("aria-disabled", "true"))
    fireEvent.click(reconnect)
    expect(apiPost).not.toHaveBeenCalled()

    if (closed) unmount()
    await act(async () => {
      answer({ data: serverStatus })
      await new Promise((resolve) => setTimeout(resolve, 20))
    })
    expect(apiPost).toHaveBeenCalledTimes(closed ? 0 : 1)
  })

  it("lets the member type another login", async () => {
    renderTab()
    fireEvent.click(await screen.findByRole("button", { name: key("useOtherCredentials") }))
    click("useAnotherIdentifier")
    fireEvent.change(screen.getByLabelText(key("login")), { target: { value: "client-43" } })
    typePassword()
    fireEvent.click(box())
    click("connect")

    await screen.findByLabelText(key("otpCode"))
    expect(apiPost).toHaveBeenCalledWith("/fortuneo/auth/initiate", {
      login: "client-43", password: "secret", remember: false,
    })
  })

  it("does not sign in while it forgets the credentials", async () => {
    serverStatus = { ...serverStatus, credentialsRemembered: false }
    apiDelete.mockImplementation(() => new Promise(() => {}))
    renderTab()
    await screen.findByLabelText(key("password"))
    typePassword()
    click("forgetCredentials")
    await waitFor(() => expect(apiDelete).toHaveBeenCalled())
    click("connect")
    expect(apiPost).not.toHaveBeenCalled()
  })

  it("forgets the credentials and goes back to the empty form", async () => {
    renderTab()
    fireEvent.click(await screen.findByRole("button", { name: key("forgetCredentials") }))

    expect(await screen.findByLabelText(key("login"))).toHaveValue("")
    expect(apiDelete).toHaveBeenCalledWith("/fortuneo/session")
    expect(box()).not.toBeChecked()
    expect(screen.queryByRole("button", { name: key("reconnect") })).not.toBeInTheDocument()
  })
})
