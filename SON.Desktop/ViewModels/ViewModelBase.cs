// SON.Desktop/ViewModels/ViewModelBase.cs — Base Class for ViewModels
//
// Architectural role in SON.Desktop:
//   - Common base class for all page ViewModels managed by NavigationService.
//   - Provides OnNavigatedTo / OnNavigatedFrom lifecycle hooks so pages start polling or refreshing
//     only while active and cancel timers when the user switches views.
using CommunityToolkit.Mvvm.ComponentModel;

namespace SON.Desktop.ViewModels
{
    /// <summary>
    /// Base <see cref="ObservableObject"/> providing navigation lifecycle hooks for SON Desktop pages.
    /// </summary>
    public abstract class ViewModelBase : ObservableObject
    {
        /// <summary>Called by <see cref="Services.NavigationService"/> when this page becomes the active view.</summary>
        public virtual void OnNavigatedTo() { }
        /// <summary>Called by <see cref="Services.NavigationService"/> before switching away to another page.</summary>
        public virtual void OnNavigatedFrom() { }
    }
}

