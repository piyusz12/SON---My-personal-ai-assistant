// SON.Desktop/ViewModels/MemoryViewModel.cs — Structured Long-Term Memory ViewModel
//
// Architectural role in SON.Desktop:
//   - Browses, searches, adds, and deletes structured long-term SQLite facts via IPC (`memory_list/add/delete`).
//   - Maintains an unfiltered backing list (`_allFacts`) for instant client-side filtering via `SearchQuery`,
//     and protects fact deletion with IConfirmationService.
using System;
using System.Collections.ObjectModel;
using System.Linq;
using System.Threading.Tasks;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using SON.Desktop.Models;
using SON.Desktop.Services;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// ViewModel for inspecting, filtering, adding, and deleting persisted long-term memory facts.
    /// </summary>
    public partial class MemoryViewModel : ViewModelBase
    {
        private readonly IIpcClient _ipcClient;
        private readonly IConfirmationService? _confirmationService;

        [ObservableProperty]
        private string searchQuery = string.Empty;

        [ObservableProperty]
        private string newFactText = string.Empty;

        [ObservableProperty]
        private string newFactCategory = "general";

        [ObservableProperty]
        private MemoryFactItem? selectedFact;

        [ObservableProperty]
        private bool isLoading = false;

        [ObservableProperty]
        private string statusMessage = string.Empty;

        [ObservableProperty]
        private bool memoryEnabled = true;

        [ObservableProperty]
        private string editFactText = string.Empty;

        [ObservableProperty]
        private string editFactCategory = "general";

        [ObservableProperty]
        private string clearCategoryInput = "general";

        public ObservableCollection<MemoryFactItem> Facts { get; } = new();
        private readonly ObservableCollection<MemoryFactItem> _allFacts = new();

        public MemoryViewModel(IIpcClient ipcClient, IConfirmationService? confirmationService = null)
        {
            _ipcClient = ipcClient;
            _confirmationService = confirmationService;
        }

        /// <summary>Loads persisted facts from the backend when entering the Memory page.</summary>
        public override void OnNavigatedTo()
        {
            base.OnNavigatedTo();
            _ = LoadFactsAsync();
        }

        /// <summary>Fetches memory facts via <c>memory_list</c> and populates both backing and filtered lists.</summary>
        [RelayCommand]
        public async Task LoadFactsAsync()
        {
            if (!_ipcClient.IsConnected)
            {
                StatusMessage = "Backend disconnected: Cannot load persistent memory facts.";
                return;
            }

            IsLoading = true;
            StatusMessage = "Loading memory facts from SQLite...";
            try
            {
                var prof = await _ipcClient.GetActiveProfileAsync();
                if (prof != null)
                {
                    MemoryEnabled = prof.Privacy.MemoryEnabled;
                }
                var facts = await _ipcClient.GetMemoryFactsAsync();
                UiThread.Run(() =>
                {
                    _allFacts.Clear();
                    Facts.Clear();

                    foreach (var f in facts)
                    {
                        _allFacts.Add(f);
                        Facts.Add(f);
                    }

                    StatusMessage = $"Loaded {facts.Count} persistent memory records.";
                });
            }
            catch (Exception ex)
            {
                StatusMessage = $"Failed to load memory: {ex.Message}";
            }
            finally
            {
                IsLoading = false;
            }
        }

        partial void OnSearchQueryChanged(string value)
        {
            Facts.Clear();
            var filtered = string.IsNullOrWhiteSpace(value)
                ? _allFacts
                : _allFacts.Where(f => f.Fact.Contains(value, StringComparison.OrdinalIgnoreCase) ||
                                       f.Category.Contains(value, StringComparison.OrdinalIgnoreCase));

            foreach (var f in filtered)
            {
                Facts.Add(f);
            }
        }

        /// <summary>Persists a new memory fact via <c>memory_add</c> and reloads the list.</summary>
        [RelayCommand]
        public async Task AddFactAsync()
        {
            if (string.IsNullOrWhiteSpace(NewFactText)) return;
            if (!_ipcClient.IsConnected)
            {
                StatusMessage = "Error: Backend disconnected.";
                return;
            }

            IsLoading = true;
            try
            {
                bool success = await _ipcClient.AddMemoryFactAsync(NewFactText.Trim(), NewFactCategory);
                if (success)
                {
                    NewFactText = string.Empty;
                    StatusMessage = "Fact stored successfully in persistent SQLite memory.";
                    await LoadFactsAsync();
                }
                else
                {
                    StatusMessage = "Failed to store fact.";
                }
            }
            catch (Exception ex)
            {
                StatusMessage = $"Error: {ex.Message}";
            }
            finally
            {
                IsLoading = false;
            }
        }

        /// <summary>Requests user confirmation and deletes the selected fact via <c>memory_delete</c>.</summary>
        [RelayCommand]
        public async Task DeleteSelectedFactAsync()
        {
            if (SelectedFact == null) return;
            if (!_ipcClient.IsConnected)
            {
                StatusMessage = "Error: Backend disconnected.";
                return;
            }

            if (_confirmationService != null)
            {
                bool ok = await _confirmationService.ConfirmAsync(
                    "Delete Memory Fact",
                    $"Permanently delete memory #{SelectedFact.Id} ('{SelectedFact.Fact}')?",
                    "Delete Fact",
                    isDanger: true);
                if (!ok) return;
            }

            IsLoading = true;
            try
            {
                bool success = await _ipcClient.DeleteMemoryFactAsync(SelectedFact.Id);
                if (success)
                {
                    StatusMessage = $"Deleted fact #{SelectedFact.Id}.";
                    await LoadFactsAsync();
                }
                else
                {
                    StatusMessage = "Failed to delete fact.";
                }
            }
            catch (Exception ex)
            {
                StatusMessage = $"Error: {ex.Message}";
            }
            finally
            {
                IsLoading = false;
            }
        }

        partial void OnSelectedFactChanged(MemoryFactItem? value)
        {
            if (value == null) return;
            EditFactText = value.Fact;
            EditFactCategory = value.Category;
            ClearCategoryInput = value.Category;
        }

        [RelayCommand]
        public async Task SaveEditedFactAsync()
        {
            if (SelectedFact == null || string.IsNullOrWhiteSpace(EditFactText) || !_ipcClient.IsConnected) return;
            if (await _ipcClient.EditMemoryFactAsync(SelectedFact.Id, EditFactText.Trim(), EditFactCategory.Trim()))
            {
                StatusMessage = $"Updated memory fact #{SelectedFact.Id}.";
                await LoadFactsAsync();
            }
        }

        [RelayCommand]
        public async Task ClearCategoryAsync()
        {
            if (string.IsNullOrWhiteSpace(ClearCategoryInput) || !_ipcClient.IsConnected) return;
            if (_confirmationService != null)
            {
                bool ok = await _confirmationService.ConfirmAsync(
                    "Clear Memory Category",
                    $"Delete all facts in category '{ClearCategoryInput}' for the active profile?",
                    "Clear Category",
                    isDanger: true);
                if (!ok) return;
            }
            int removed = await _ipcClient.ClearMemoryCategoryAsync(ClearCategoryInput.Trim());
            StatusMessage = $"Removed {removed} fact(s) from '{ClearCategoryInput.Trim()}'.";
            await LoadFactsAsync();
        }

        [RelayCommand]
        public async Task ToggleMemoryPersistenceAsync()
        {
            if (!_ipcClient.IsConnected) return;
            if (await _ipcClient.SetMemoryEnabledAsync(MemoryEnabled))
            {
                StatusMessage = MemoryEnabled
                    ? "Profile memory persistence enabled."
                    : "Profile memory persistence paused (new chats will not recall or store personal memory).";
            }
        }

        [RelayCommand]
        public async Task PinSelectedFactAsync()
        {
            if (SelectedFact == null || !_ipcClient.IsConnected) return;
            long fid = SelectedFact.Id;
            bool nextPinned = !SelectedFact.Pinned;
            if (await _ipcClient.PinMemoryFactAsync(fid, nextPinned))
            {
                await LoadFactsAsync();
                StatusMessage = nextPinned
                    ? $"Pinned memory #{fid} (protected from expiration/decay)."
                    : $"Unpinned memory #{fid}.";
            }
        }

        [RelayCommand]
        public async Task ExcludeSelectedFactAsync()
        {
            if (SelectedFact == null || !_ipcClient.IsConnected) return;
            long fid = SelectedFact.Id;
            if (await _ipcClient.ExcludeMemoryFactAsync(fid, true))
            {
                await LoadFactsAsync();
                StatusMessage = $"Excluded memory #{fid} from prompt recall.";
            }
        }
    }
}

